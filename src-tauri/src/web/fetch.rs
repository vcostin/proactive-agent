//! HTTP with limits on where, how long and how much.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{ACCEPT, CONTENT_TYPE, LOCATION};
use reqwest::{redirect, Client, RequestBuilder, Response, StatusCode};
use url::Url;

use super::address::{self, Reach};

/// For everything: looking up the name, all redirects and the download.
const TOTAL_LIMIT: Duration = Duration::from_secs(20);
const CONNECT_LIMIT: Duration = Duration::from_secs(8);
/// After decompression. The rest of a longer page is not read.
pub(super) const MAX_BYTES: usize = 5 * 1024 * 1024;
const MAX_REDIRECTS: usize = 5;
/// Says honestly that this is a program, and nothing about the user or the computer.
const USER_AGENT: &str = "Mozilla/5.0 (compatible; DesktopAssistant/1.0)";

pub struct Http {
    client: Client,
    reach: Reach,
}

/// What a server sent.
pub struct Body {
    pub url: Url,
    pub content_type: String,
    pub bytes: Vec<u8>,
}

impl Http {
    pub fn new(reach: Reach) -> Self {
        let mut client = Client::builder()
            .user_agent(USER_AGENT)
            // Each hop is checked in `get`.
            .redirect(redirect::Policy::none())
            // A proxy would look names up itself, past the check in `PublicOnly`.
            .no_proxy()
            .referer(false)
            .connect_timeout(CONNECT_LIMIT);
        if reach == Reach::Public {
            client = client.dns_resolver(Arc::new(PublicOnly));
        }
        Self { client: client.build().expect("static HTTP client config is valid"), reach }
    }

    /// Fetch a page, following redirects.
    pub async fn get(&self, url: &Url) -> Result<Body, String> {
        limited(async {
            let mut url = url.clone();
            for _ in 0..=MAX_REDIRECTS {
                address::check(&url, self.reach)?;
                let request = self.client.get(url.clone()).header(ACCEPT, "text/html,application/xhtml+xml,text/*;q=0.9,*/*;q=0.5");
                let response = request.send().await.map_err(explain)?;
                if !response.status().is_redirection() {
                    return read(accept_status(response)?).await;
                }
                let target = response.headers().get(LOCATION).and_then(|l| std::str::from_utf8(l.as_bytes()).ok());
                url = target.and_then(|t| url.join(t).ok()).ok_or("The site sent an answer that makes no sense.")?;
            }
            Err("The site keeps sending the visitor from one address to another.".into())
        })
        .await
    }

    /// Send a prepared request to a fixed service. Redirects are not followed.
    pub async fn call(&self, build: impl FnOnce(&Client) -> RequestBuilder) -> Result<(StatusCode, Vec<u8>), String> {
        let request = build(&self.client).build().map_err(|_| "This is not a usable address.")?;
        address::check(request.url(), self.reach)?;
        limited(async {
            let response = self.client.execute(request).await.map_err(explain)?;
            Ok((response.status(), read(response).await?.bytes))
        })
        .await
    }
}

async fn limited<T>(work: impl std::future::Future<Output = Result<T, String>>) -> Result<T, String> {
    tokio::time::timeout(TOTAL_LIMIT, work).await.unwrap_or_else(|_| Err(TOO_SLOW.into()))
}

const TOO_SLOW: &str = "The site took too long to answer.";

async fn read(response: Response) -> Result<Body, String> {
    let url = response.url().clone();
    let header = response.headers().get(CONTENT_TYPE).and_then(|v| v.to_str().ok());
    let content_type = header.unwrap_or_default().to_lowercase();
    let mut bytes = Vec::new();
    let mut stream = response.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(explain)?;
        bytes.extend_from_slice(&chunk[..chunk.len().min(MAX_BYTES - bytes.len())]);
        if bytes.len() == MAX_BYTES {
            break;
        }
    }
    Ok(Body { url, content_type, bytes })
}

fn accept_status(response: Response) -> Result<Response, String> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let n = status.as_u16();
    Err(match n {
        401 | 402 | 403 | 407 | 451 => {
            format!("The site refused to show the page (error {n}). It may need a login, or not allow programs to read it.")
        }
        404 | 410 => format!("There is no page at this address (error {n})."),
        429 => "The site is refusing visits for now because there were too many (error 429).".into(),
        500..=599 => format!("The site has a problem of its own (error {n})."),
        _ => format!("The site answered with error {n}."),
    })
}

fn explain(e: reqwest::Error) -> String {
    let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(&e);
    let mut details = String::new();
    while let Some(c) = cause {
        if c.is::<OnlyLocal>() {
            return address::LOCAL_ADDRESS.into();
        }
        if c.is::<NotFound>() {
            return "The site could not be found. The address may be wrong, or this computer is offline.".into();
        }
        details.push_str(&format!("{c} "));
        cause = c.source();
    }
    if e.is_timeout() {
        TOO_SLOW.into()
    } else if details.to_lowercase().contains("certificate") {
        "The site cannot prove that it is what it claims to be (its certificate is not valid).".into()
    } else if e.is_connect() {
        "The site could not be reached.".into()
    } else {
        "The connection to the site broke off.".into()
    }
}

/// Looks up names, but only hands out addresses on the public internet. The connection is
/// made to exactly these, so a name cannot lead elsewhere a moment after it was checked.
struct PublicOnly;

#[derive(Debug)]
struct OnlyLocal;
#[derive(Debug)]
struct NotFound;

impl Resolve for PublicOnly {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let found: Vec<IpAddr> = match tokio::net::lookup_host((name.as_str(), 0)).await {
                Ok(found) => found.map(|a| a.ip()).collect(),
                Err(_) => return Err(NotFound.into()),
            };
            if found.is_empty() {
                return Err(NotFound.into());
            }
            let public: Vec<SocketAddr> =
                found.into_iter().filter(|ip| address::is_public(*ip)).map(|ip| SocketAddr::new(ip, 0)).collect();
            if public.is_empty() {
                return Err(OnlyLocal.into());
            }
            Ok(Box::new(public.into_iter()) as Addrs)
        })
    }
}

impl std::fmt::Display for OnlyLocal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the name leads to a local address")
    }
}
impl std::error::Error for OnlyLocal {}

impl std::fmt::Display for NotFound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the name does not exist")
    }
}
impl std::error::Error for NotFound {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orchestrator::testing::{serve, Response as Stub};

    fn stub(status: u16, headers: &'static str, body: String) -> Stub {
        // The stub writes this into its header line, which leaves room for more headers.
        Stub { status, content_type: headers, chunks: vec![(Duration::ZERO, body)] }
    }

    async fn get(port: u16, path: &str) -> Result<Body, String> {
        Http::new(Reach::Anywhere).get(&format!("http://127.0.0.1:{port}{path}").parse().unwrap()).await
    }

    #[tokio::test]
    async fn redirects_are_followed_and_errors_explained() {
        let server = serve(|path, _| async move {
            match path.as_str() {
                "/old" => stub(302, "text/plain\r\nLocation: /new?a=1", String::new()),
                "/new?a=1" => stub(200, "text/html; charset=UTF-8", "hello".into()),
                "/loop" => stub(301, "text/plain\r\nLocation: /loop", String::new()),
                "/nowhere" => stub(302, "text/plain", String::new()),
                "/file" => stub(302, "text/plain\r\nLocation: file:///etc/passwd", String::new()),
                "/login" => stub(403, "text/html", "x".into()),
                "/long" => stub(200, "text/html", "x".repeat(MAX_BYTES + 10)),
                _ => stub(404, "text/html", "x".into()),
            }
        })
        .await
        .unwrap();
        let body = get(server.port, "/old").await.unwrap();
        assert_eq!((body.url.path(), body.content_type.as_str(), body.bytes.as_slice()), ("/new", "text/html; charset=utf-8", &b"hello"[..]));
        assert_eq!(get(server.port, "/long").await.unwrap().bytes.len(), MAX_BYTES);
        for (path, want) in [
            ("/loop", "one address to another"), ("/nowhere", "no sense"), ("/file", "Only http"),
            ("/login", "error 403"), ("/missing", "error 404"),
        ] {
            let error = get(server.port, path).await.err().unwrap();
            assert!(error.contains(want), "{path}: {error}");
        }
    }

    #[tokio::test]
    async fn a_name_that_leads_to_this_computer_is_not_opened() {
        let resolved = |name: &str| PublicOnly.resolve(name.parse().unwrap());
        assert!(resolved("localhost").await.err().unwrap().is::<OnlyLocal>());
        // The same through the client, with the check of the name itself left out.
        let client = Http::new(Reach::Public).client;
        let error = client.get("http://localhost:9/").send().await.unwrap_err();
        assert_eq!(explain(error), address::LOCAL_ADDRESS);
        let error = Http::new(Reach::Public).get(&"http://127.0.0.1:9/".parse().unwrap()).await.err().unwrap();
        assert_eq!(error, address::LOCAL_ADDRESS);
    }

    #[tokio::test]
    async fn a_public_address_cannot_redirect_to_a_local_one() {
        // `check` runs for every hop, and is the only thing between a redirect and the client.
        let server = serve(|_, _| async { stub(302, "text/plain\r\nLocation: http://192.168.1.1/admin", String::new()) }).await.unwrap();
        let http = Http { client: Http::new(Reach::Anywhere).client, reach: Reach::Public };
        let error = http.get(&format!("http://127.0.0.1:{}/", server.port).parse().unwrap()).await.err().unwrap();
        assert_eq!(error, address::LOCAL_ADDRESS);
    }
}
