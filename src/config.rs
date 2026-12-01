use serde::{Deserialize, Serialize};
use std::error::Error;
use std::fmt;
use url::Url;
use uuid::Uuid;

const PRIVATE_CONFIG: &str = include_str!("../config.toml");
const DEFAULT_ECH: &str = "https://1.1.1.1/dns-query";

#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    pub domain: String,
    pub uuid: String,
    pub secret_path: String,
    pub github_url: String,
    #[serde(default)]
    pub name: String,
    #[serde(default = "default_ech")]
    pub ech: String,
    pub xmux: XmuxConfig,
    #[serde(skip)]
    uuid_bytes: [u8; 16],
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(untagged)]
pub enum XmuxValue {
    Number(u64),
    Text(String),
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct XmuxConfig {
    #[serde(rename = "maxConnections", skip_serializing_if = "Option::is_none")]
    pub max_connections: Option<XmuxValue>,
    #[serde(rename = "maxConcurrency", skip_serializing_if = "Option::is_none")]
    pub max_concurrency: Option<XmuxValue>,
    #[serde(rename = "cMaxReuseTimes", skip_serializing_if = "Option::is_none")]
    pub c_max_reuse_times: Option<XmuxValue>,
    #[serde(rename = "hMaxRequestTimes", skip_serializing_if = "Option::is_none")]
    pub h_max_request_times: Option<XmuxValue>,
    #[serde(rename = "hMaxReusableSecs", skip_serializing_if = "Option::is_none")]
    pub h_max_reusable_secs: Option<XmuxValue>,
    #[serde(rename = "hKeepAlivePeriod", skip_serializing_if = "Option::is_none")]
    pub h_keep_alive_period: Option<u32>,
}

fn default_ech() -> String {
    DEFAULT_ECH.to_owned()
}

#[derive(Debug)]
pub enum ConfigError {
    Toml(toml::de::Error),
    InvalidDomain,
    InvalidUuid(uuid::Error),
    InvalidSecretPath,
    InvalidGithubUrl,
    ConflictingXmuxLimits,
}

impl fmt::Display for ConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Toml(error) => write!(formatter, "invalid config.toml: {error}"),
            Self::InvalidDomain => formatter
                .write_str("domain must be a hostname without a scheme, path, port, or whitespace"),
            Self::InvalidUuid(error) => write!(formatter, "invalid VLESS UUID: {error}"),
            Self::InvalidSecretPath => {
                formatter.write_str("secret_path must start with / and contain no ? or #")
            }
            Self::InvalidGithubUrl => formatter.write_str("github_url must be a valid HTTPS URL"),
            Self::ConflictingXmuxLimits => {
                formatter.write_str("maxConnections and maxConcurrency are mutually exclusive")
            }
        }
    }
}

impl Error for ConfigError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Toml(error) => Some(error),
            Self::InvalidUuid(error) => Some(error),
            _ => None,
        }
    }
}

impl Config {
    pub fn load() -> Result<Self, ConfigError> {
        Self::from_toml(PRIVATE_CONFIG)
    }

    pub fn uuid_bytes(&self) -> [u8; 16] {
        self.uuid_bytes
    }

    pub(crate) fn from_toml(source: &str) -> Result<Self, ConfigError> {
        let mut config: Self = toml::from_str(source).map_err(ConfigError::Toml)?;
        config.validate()?;
        Ok(config)
    }

    fn validate(&mut self) -> Result<(), ConfigError> {
        if self.domain.is_empty()
            || self.domain.chars().any(|character| {
                character.is_whitespace() || matches!(character, '/' | '\\' | ':' | '?' | '#' | '@')
            })
        {
            return Err(ConfigError::InvalidDomain);
        }

        self.uuid_bytes = Uuid::parse_str(&self.uuid)
            .map_err(ConfigError::InvalidUuid)?
            .into_bytes();

        if !self.secret_path.starts_with('/')
            || self.secret_path.contains(['?', '#'])
            || self.secret_path.chars().any(char::is_whitespace)
        {
            return Err(ConfigError::InvalidSecretPath);
        }

        let github_url = Url::parse(&self.github_url).map_err(|_| ConfigError::InvalidGithubUrl)?;
        if github_url.scheme() != "https" || github_url.host_str().is_none() {
            return Err(ConfigError::InvalidGithubUrl);
        }

        if self.xmux.max_connections.is_some() && self.xmux.max_concurrency.is_some() {
            return Err(ConfigError::ConflictingXmuxLimits);
        }

        let name = self.name.trim();
        self.name = if name.is_empty() {
            self.domain.clone()
        } else {
            name.to_owned()
        };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID: &str = r#"
domain = "example.com"
uuid = "00112233-4455-6677-8899-aabbccddeeff"
secret_path = "/private/path"
github_url = "https://github.com/example/project"

[xmux]
maxConnections = 1
"#;

    #[test]
    fn loads_defaults_and_uuid_bytes() {
        let config = Config::from_toml(VALID).unwrap();
        assert_eq!(config.name, "example.com");
        assert_eq!(config.ech, DEFAULT_ECH);
        assert_eq!(
            config.uuid_bytes(),
            [
                0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd,
                0xee, 0xff,
            ]
        );
    }

    #[test]
    fn rejects_invalid_domains_and_urls() {
        for domain in ["https://example.com", "example.com:443", "example.com/path"] {
            let source = VALID.replace("example.com\"", &format!("{domain}\""));
            assert!(matches!(
                Config::from_toml(&source),
                Err(ConfigError::InvalidDomain)
            ));
        }

        let source = VALID.replace("https://github.com", "http://github.com");
        assert!(matches!(
            Config::from_toml(&source),
            Err(ConfigError::InvalidGithubUrl)
        ));
    }

    #[test]
    fn rejects_conflicting_xmux_limits() {
        let source = VALID.replace(
            "maxConnections = 1",
            "maxConnections = 1\nmaxConcurrency = 2",
        );
        assert!(matches!(
            Config::from_toml(&source),
            Err(ConfigError::ConflictingXmuxLimits)
        ));
    }
}
