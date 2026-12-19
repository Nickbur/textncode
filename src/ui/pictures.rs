//! The pictures of a Markdown preview: from the folder of the file and from
//! the web (spec 5.3).

use super::preview::decoded;
use gpui_kit::http_client::{AsyncBody, HttpClient, Request, Response, Url, http};
use gpui_kit::*;
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::time::Duration;

/// A picture larger than this is not a picture for a page.
const MOST: u64 = 32 * 1024 * 1024;
const PATIENCE: Duration = Duration::from_secs(20);

/// Where a picture named `address` in a file of `folder` is taken from.
pub(super) fn source(folder: Option<&Path>, address: &str) -> ImageSource {
    if is_web(address) || address.starts_with("data:") {
        return ImageSource::Resource(Resource::Uri(address.to_string().into()));
    }
    let name = address.split(['?', '#']).next().unwrap_or(address);
    let name = decoded(name.strip_prefix("file://").unwrap_or(name));
    // "/docs/a.png" on GitHub is counted from the repository; here the folder
    // of the file is the nearest thing to it.
    let path = match folder {
        Some(folder) if !Path::new(&name).is_absolute() => {
            let inside = name.trim_start_matches(['/', '\\']);
            above(folder, inside).unwrap_or_else(|| folder.join(inside))
        }
        _ => Path::new(&name).to_path_buf(),
    };
    path.into()
}

/// The folder itself first, then the ones above it: a name that begins with
/// "/" is counted from the top of the repository.
fn above(folder: &Path, name: &str) -> Option<std::path::PathBuf> {
    folder
        .ancestors()
        .take(6)
        .map(|folder| folder.join(name))
        .find(|path| path.is_file())
}

fn is_web(address: &str) -> bool {
    address.starts_with("https://") || address.starts_with("http://")
}

/// Gives the toolkit the way to the web it has none of by itself.
pub(super) fn install(cx: &mut App) {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(PATIENCE))
        .http_status_as_error(false)
        .user_agent(concat!("textncode/", env!("CARGO_PKG_VERSION")))
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .new_agent();
    let web = Web {
        agent,
        executor: cx.background_executor().clone(),
    };
    cx.set_http_client(std::sync::Arc::new(web));
}

struct Web {
    agent: ureq::Agent,
    executor: BackgroundExecutor,
}

type Answer = anyhow::Result<Response<AsyncBody>>;

impl HttpClient for Web {
    fn user_agent(&self) -> Option<&http::HeaderValue> {
        None
    }

    fn proxy(&self) -> Option<&Url> {
        None
    }

    fn send(
        &self,
        request: Request<AsyncBody>,
    ) -> Pin<Box<dyn Future<Output = Answer> + Send + 'static>> {
        let (agent, address) = (self.agent.clone(), request.uri().to_string());
        Box::pin(self.executor.spawn(async move { get(&agent, &address) }))
    }
}

fn get(agent: &ureq::Agent, address: &str) -> Answer {
    let mut answer = agent.get(address).call()?;
    let status = answer.status();
    let bytes = answer.body_mut().with_config().limit(MOST).read_to_vec()?;
    Ok(Response::builder().status(status).body(bytes.into())?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;
    // The glob of GPUI brings a `test` of its own along.
    use std::io::{BufRead as _, BufReader, Write as _};
    use std::prelude::v1::test;

    fn path_of(source: ImageSource) -> Option<std::path::PathBuf> {
        match source {
            ImageSource::Resource(Resource::Path(path)) => Some(path.to_path_buf()),
            _ => None,
        }
    }

    #[test]
    fn pictures_come_from_the_folder_or_from_the_web() {
        let dir = Folder::new("pictures");
        dir.write("docs/my logo.png", "");
        dir.write("docs/text/a.md", "");
        let text = dir.0.join("docs").join("text");
        let of = |address: &str| path_of(source(Some(&text), address));
        assert_eq!(of("https://x.org/a.png"), None);
        assert_eq!(of("data:image/png;base64,AAAA"), None);
        // Found above the file, wherever the name is counted from.
        let logo = dir.0.join("docs").join("my logo.png");
        assert_eq!(of("my%20logo.png?raw=true"), Some(logo));
        assert_eq!(of("no.png"), Some(text.join("no.png")));
        assert_eq!(
            path_of(source(None, "no.png")),
            Some(Path::new("no.png").into())
        );
    }

    #[test]
    fn the_web_answers_with_a_status_and_bytes() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/a.png", server.local_addr().unwrap());
        let served = std::thread::spawn(move || {
            let (mut stream, _) = server.accept().unwrap();
            let mut asked = String::new();
            BufReader::new(&stream).read_line(&mut asked).unwrap();
            stream
                .write_all(
                    b"HTTP/1.1 404 Not Found\r\ncontent-length: 4\r\nconnection: close\r\n\r\nnone",
                )
                .unwrap();
            asked
        });
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build()
            .new_agent();
        let answer = get(&agent, &address).unwrap();
        assert_eq!(answer.status(), http::StatusCode::NOT_FOUND);
        assert!(served.join().unwrap().starts_with("GET /a.png"));
        assert!(get(&agent, "http://127.0.0.1:1/").is_err());
    }
}
