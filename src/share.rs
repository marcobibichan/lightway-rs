use crate::config::{Config, XmuxConfig};
use serde::Serialize;
use std::error::Error;
use std::fmt;
use url::Url;

#[derive(Serialize)]
struct Extra<'a> {
    xmux: &'a XmuxConfig,
}

#[derive(Debug)]
pub enum ShareError {
    Url(url::ParseError),
    Json(serde_json::Error),
}

impl fmt::Display for ShareError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Url(error) => write!(formatter, "could not build VLESS URL: {error}"),
            Self::Json(error) => write!(formatter, "could not encode XMUX settings: {error}"),
        }
    }
}

impl Error for ShareError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Url(error) => Some(error),
            Self::Json(error) => Some(error),
        }
    }
}

pub fn build_vless_link(config: &Config) -> Result<String, ShareError> {
    let extra = serde_json::to_string(&Extra { xmux: &config.xmux }).map_err(ShareError::Json)?;
    let base = format!("vless://{}@{}:443", config.uuid, config.domain);
    let mut url = Url::parse(&base).map_err(ShareError::Url)?;

    url.query_pairs_mut()
        .append_pair("encryption", "none")
        .append_pair("security", "tls")
        .append_pair("sni", &config.domain)
        .append_pair("fp", "chrome")
        .append_pair("alpn", "h2")
        .append_pair("type", "xhttp")
        .append_pair("host", &config.domain)
        .append_pair("path", &config.secret_path)
        .append_pair("mode", "stream-one")
        .append_pair("ech", &config.ech)
        .append_pair("extra", &extra);
    url.set_fragment(Some(&config.name));

    Ok(url.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use std::collections::HashMap;

    fn config() -> Config {
        Config::from_toml(
            r#"
domain = "example.com"
uuid = "00112233-4455-6677-8899-aabbccddeeff"
secret_path = "/private/path"
github_url = "https://github.com/example/project"
name = "節點 #1"

[xmux]
maxConnections = 1
cMaxReuseTimes = 0
hMaxRequestTimes = "600-900"
hMaxReusableSecs = "1800-3000"
hKeepAlivePeriod = 0
"#,
        )
        .unwrap()
    }

    #[test]
    fn builds_a_stream_one_xhttp_link() {
        let link = build_vless_link(&config()).unwrap();
        let url = Url::parse(&link).unwrap();
        let query: HashMap<String, String> = url.query_pairs().into_owned().collect();

        assert_eq!(url.scheme(), "vless");
        assert_eq!(url.username(), "00112233-4455-6677-8899-aabbccddeeff");
        assert_eq!(url.host_str(), Some("example.com"));
        assert_eq!(url.port(), Some(443));
        assert_eq!(url.fragment(), Some("%E7%AF%80%E9%BB%9E%20#1"));
        assert_eq!(query.get("mode").map(String::as_str), Some("stream-one"));
        assert_eq!(query.get("type").map(String::as_str), Some("xhttp"));
        assert_eq!(query.get("path").map(String::as_str), Some("/private/path"));
        assert_eq!(
            query.get("ech").map(String::as_str),
            Some("https://1.1.1.1/dns-query")
        );
        assert_eq!(query.get("encryption").map(String::as_str), Some("none"));
        assert!(!query.contains_key("flow"));
    }

    #[test]
    fn extra_contains_only_configured_xmux_fields() {
        let link = build_vless_link(&config()).unwrap();
        let url = Url::parse(&link).unwrap();
        let extra = url
            .query_pairs()
            .find(|(key, _)| key == "extra")
            .map(|(_, value)| value.into_owned())
            .unwrap();
        let decoded: Value = serde_json::from_str(&extra).unwrap();

        assert_eq!(
            decoded,
            json!({"xmux": {
                "maxConnections": 1,
                "cMaxReuseTimes": 0,
                "hMaxRequestTimes": "600-900",
                "hMaxReusableSecs": "1800-3000",
                "hKeepAlivePeriod": 0
            }})
        );
        assert!(decoded["xmux"].get("maxConcurrency").is_none());
    }
}
