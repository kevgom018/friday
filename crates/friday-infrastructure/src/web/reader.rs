//! Fetches one page. It sends no cookies, no sign-in and no referrer, and it gives up on
//! anything slow, large or that isn't text.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use async_trait::async_trait;
use friday_application::ports::PageReader;
use friday_domain::web::{Page, WebAddress};
use reqwest::header::{ACCEPT, CONTENT_TYPE, LOCATION};
use reqwest::redirect::Policy;
use reqwest::{Client, Response};
use tokio::sync::Semaphore;
use tokio::time::timeout;

use super::guard::{Guard, Inside};
use super::{read_at_most, text};
use crate::llm::CONNECT;

const MOST_REDIRECTS: usize = 5;
/// For the whole fetch, redirects included.
const FETCH_TIME: Duration = Duration::from_secs(20);
const LARGEST_PAGE: usize = 3 * 1024 * 1024;
/// Turning a page into text takes milliseconds, unless it was made to be slow.
const PARSE_TIME: Duration = Duration::from_secs(10);
/// How many pages may be turned into text at once. One that never ends can't be stopped, so
/// this is also how many processor cores such pages could ever take.
const PARSERS: usize = 2;

pub struct HttpPageReader {
    http: Client,
    guard: Guard,
    parsers: Arc<Semaphore>,
}

impl HttpPageReader {
    #[cfg(not(test))]
    pub fn new() -> Result<Self> {
        Self::with(Guard::new())
    }

    pub(super) fn with(guard: Guard) -> Result<Self> {
        Ok(Self {
            http: Client::builder()
                .connect_timeout(CONNECT)
                .dns_resolver(Arc::new(guard))
                // A proxy would do the resolving and connecting, unchecked.
                .no_proxy()
                // Each redirect is followed by `fetch`, after checking where it leads.
                .redirect(Policy::none())
                .user_agent(concat!(
                    "Mozilla/5.0 (compatible; Friday/",
                    env!("CARGO_PKG_VERSION"),
                    ")"
                ))
                .build()?,
            guard,
            parsers: Arc::new(Semaphore::new(PARSERS)),
        })
    }

    /// Follows redirects to the page itself.
    async fn fetch(&self, address: &WebAddress) -> Result<(WebAddress, Response)> {
        let mut address = address.clone();
        for _ in 0..=MOST_REDIRECTS {
            self.guard.check(&address)?;
            let request = self
                .http
                .get(address.url().clone())
                .header(ACCEPT, "text/html, text/plain;q=0.9, */*;q=0.1");
            let response = request.send().await.map_err(|err| explain(&err, &address))?;
            let status = response.status();
            if !status.is_redirection() {
                if !status.is_success() {
                    bail!("the site answered {status}");
                }
                return Ok((address, response));
            }
            let leads_to = response.headers().get(LOCATION).and_then(|to| to.to_str().ok());
            let leads_to =
                leads_to.with_context(|| format!("the site answered {status} without saying where to go"))?;
            address = address
                .join(leads_to)
                .context("the site redirects somewhere Friday can't go")?;
        }
        bail!("the site keeps redirecting")
    }
}

fn explain(err: &reqwest::Error, address: &WebAddress) -> anyhow::Error {
    if Inside::caused(err) {
        return anyhow!(Inside);
    }
    let host = address.url().host_str().unwrap_or_default();
    if err.is_connect() {
        anyhow!("could not connect to {host}; the address may be wrong, or this computer offline")
    } else {
        anyhow!("{host} didn't answer properly")
    }
}

#[async_trait]
impl PageReader for HttpPageReader {
    async fn read(&self, address: &WebAddress) -> Result<Page> {
        let fetching = async {
            let (address, response) = self.fetch(address).await?;
            let content_type = response.headers().get(CONTENT_TYPE).and_then(|kind| kind.to_str().ok());
            let kind = text::Kind::of(content_type)?;
            let (body, _) = read_at_most(response, LARGEST_PAGE).await?;
            Ok::<_, anyhow::Error>((address, kind, body))
        };
        let (address, kind, body) = match timeout(FETCH_TIME, fetching).await {
            Ok(fetched) => fetched?,
            Err(_) => bail!("the site took longer than {} seconds", FETCH_TIME.as_secs()),
        };
        let base = address.clone();
        let parsing = async {
            let permit = self.parsers.clone().acquire_owned().await?;
            tokio::task::spawn_blocking(move || {
                let _permit = permit; // given back when the work ends, not when the wait does
                kind.read(&body, &base)
            })
            .await
            .context("the page couldn't be turned into text")?
        };
        let (title, text) = match timeout(PARSE_TIME, parsing).await {
            Ok(parsed) => parsed?,
            Err(_) => bail!("the page is too complicated to turn into text"),
        };
        if text.trim().is_empty() {
            bail!("the page has no text to read; it may only work in a browser");
        }
        Ok(Page { address, title, text })
    }
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr};
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;

    use super::*;

    const HERE: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

    /// Stands in for the public internet: `*.test` is the server on this computer, which is
    /// allowed here. Everything else is checked as always.
    fn reader() -> HttpPageReader {
        HttpPageReader::with(Guard {
            answers: |name| match name {
                "rebind.test" => vec![HERE, "10.0.0.1".parse().unwrap()],
                "home.test" => vec!["192.168.1.1".parse().unwrap()],
                "tailscale.test" => vec!["100.100.1.1".parse().unwrap()],
                "six.test" => vec!["::ffff:10.0.0.1".parse().unwrap()],
                _ => vec![HERE],
            },
            allowed: |ip| ip == HERE,
        })
        .unwrap()
    }

    /// Answers every request with what `site` says for its path, and counts them.
    async fn serve(site: fn(&str, u16) -> String) -> (u16, Arc<AtomicUsize>) {
        let listener = TcpListener::bind((HERE, 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let count = Arc::new(AtomicUsize::new(0));
        let seen = count.clone();
        tokio::spawn(async move {
            loop {
                let (stream, _) = listener.accept().await.unwrap();
                let seen = seen.clone();
                tokio::spawn(async move {
                    let mut stream = BufReader::new(stream);
                    let mut first = String::new();
                    stream.read_line(&mut first).await.unwrap();
                    let mut line = String::new();
                    while stream.read_line(&mut line).await.unwrap_or(0) > 2 {
                        line.clear();
                    }
                    seen.fetch_add(1, Ordering::SeqCst);
                    let path = first.split(' ').nth(1).unwrap_or_default();
                    let _ = stream.write_all(site(path, port).as_bytes()).await;
                });
            }
        });
        (port, count)
    }

    fn html(body: &str) -> String {
        format!("HTTP/1.1 200 OK\r\ncontent-type: text/html\r\nconnection: close\r\n\r\n{body}")
    }

    fn redirect(to: &str) -> String {
        format!("HTTP/1.1 302 Found\r\nlocation: {to}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
    }

    fn site(path: &str, port: u16) -> String {
        match path {
            "/news" => html("<title>News</title><p>Rain today. <a href='/more'>More</a></p>"),
            "/moved" => redirect("/news"),
            "/to-localhost" => redirect(&format!("http://localhost:{port}/secret")),
            "/to-home" => redirect(&format!("http://home.test:{port}/secret")),
            "/to-numbers" => redirect(&format!("http://10.0.0.1:{port}/secret")),
            "/to-v6" => redirect(&format!("http://[::1]:{port}/secret")),
            "/to-file" => redirect("file:///etc/passwd"),
            "/loop" => redirect("/loop"),
            "/pdf" => "HTTP/1.1 200 OK\r\ncontent-type: application/pdf\r\nconnection: close\r\n\r\n%PDF".into(),
            "/empty" => html("<script>render()</script>"),
            "/huge" => html(&format!("<p>start {}</p>", "word ".repeat(2_000_000))),
            "/deep" => html(&format!("{}hello", "<div>".repeat(200_000))),
            _ => "HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n".into(),
        }
    }

    async fn read(url: String) -> Result<Page> {
        reader().read(&WebAddress::parse(&url).unwrap()).await
    }

    #[tokio::test]
    async fn reads_a_page_and_follows_redirects() {
        let (port, _) = serve(site).await;
        let page = read(format!("http://site.test:{port}/moved")).await.unwrap();
        assert_eq!(page.address.as_str(), format!("http://site.test:{port}/news"));
        assert_eq!(page.title.as_deref(), Some("News"));
        assert!(page.text.contains("Rain today."), "{}", page.text);
        assert!(
            page.text.contains(&format!("http://site.test:{port}/more")),
            "{}",
            page.text
        );
    }

    #[tokio::test]
    async fn never_goes_inside_not_even_through_a_redirect_or_a_name() {
        let (port, count) = serve(site).await;
        for host in [
            "home.test",
            "tailscale.test",
            "six.test",
            "rebind.test",
            "10.0.0.1",
            "[::1]",
            "0.0.0.0",
        ] {
            let err = read(format!("http://{host}:{port}/news")).await.unwrap_err();
            assert!(err.is::<Inside>(), "{host}: {err:#}");
        }
        assert_eq!(count.load(Ordering::SeqCst), 0);
        for path in ["/to-home", "/to-numbers", "/to-v6"] {
            let err = read(format!("http://site.test:{port}{path}")).await.unwrap_err();
            assert!(err.is::<Inside>(), "{path}: {err:#}");
        }
        // Only the redirects themselves were ever asked for.
        assert_eq!(count.load(Ordering::SeqCst), 3);
        assert!(read(format!("http://site.test:{port}/to-file")).await.is_err());
    }

    #[tokio::test]
    async fn gives_up_on_what_isnt_a_readable_page() {
        let (port, _) = serve(site).await;
        for (path, why) in [
            ("/loop", "keeps redirecting"),
            ("/pdf", "PDF"),
            ("/empty", "no text"),
            ("/missing", "404"),
            ("/deep", "too complicated"),
        ] {
            let err = read(format!("http://site.test:{port}{path}")).await.unwrap_err();
            assert!(format!("{err:#}").contains(why), "{path}: {err:#}");
        }
        // Too large isn't an error: what fits is read.
        let page = read(format!("http://site.test:{port}/huge")).await.unwrap();
        assert!(page.text.starts_with("start word") && page.text.len() <= LARGEST_PAGE);
    }
}
