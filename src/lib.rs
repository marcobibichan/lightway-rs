mod config;
mod share;
mod vless;
mod xhttp;

use std::sync::OnceLock;

use config::Config;
use share::build_vless_link;
use worker::{event, Context, Env, Method, Request, Response};

static CONFIG: OnceLock<Config> = OnceLock::new();

#[event(fetch)]
async fn main(req: Request, _env: Env, ctx: Context) -> worker::Result<Response> {
    let config = config()?;
    let path = req.path();
    let is_secret = path == config.secret_path;
    let is_proxy =
        is_secret || (req.method() == Method::Post && is_xhttp_path(&path, &config.secret_path));
    if !is_proxy {
        let github_url = url::Url::parse(&config.github_url)
            .map_err(|error| worker::Error::RustError(error.to_string()))?;
        return Response::redirect(github_url);
    }

    match req.method() {
        Method::Get => {
            let link = build_vless_link(config)
                .map_err(|error| worker::Error::RustError(error.to_string()))?;
            let mut response = Response::ok(link)?;
            response.headers_mut().set("Cache-Control", "no-store")?;
            Ok(response)
        }
        Method::Post => xhttp::handle(req, ctx, config.uuid_bytes()).await,
        _ => Response::error("Method Not Allowed", 405),
    }
}

fn is_xhttp_path(path: &str, secret_path: &str) -> bool {
    path.strip_suffix('/') == Some(secret_path)
}

#[cfg(test)]
mod tests {
    use super::is_xhttp_path;

    #[test]
    fn accepts_only_one_additional_trailing_slash_for_xhttp() {
        assert!(is_xhttp_path("/secret/", "/secret"));
        assert!(!is_xhttp_path("/secret//", "/secret"));
        assert!(!is_xhttp_path("/other/", "/secret"));
        assert!(!is_xhttp_path("/secret", "/secret/"));
    }
}

fn config() -> worker::Result<&'static Config> {
    if let Some(config) = CONFIG.get() {
        return Ok(config);
    }

    let config = Config::load().map_err(|error| worker::Error::RustError(error.to_string()))?;
    let _ = CONFIG.set(config);
    CONFIG
        .get()
        .ok_or_else(|| worker::Error::RustError("failed to initialize config".into()))
}
