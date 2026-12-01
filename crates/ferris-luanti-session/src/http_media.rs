//! Downloading media from a server's remote media servers.
//!
//! A game server can announce HTTP base URLs that hold its media, so that
//! bulk downloads go to a web server or CDN instead of through the game
//! server's own UDP link. Luanti's client does the following
//! (`ClientMediaDownloader` in `clientmedia.cpp`, verified), and so does this
//! module:
//!
//! 1. Fetch `<base>index.mth` from every remote server. It lists the SHA-1 of
//!    every file that server has: `u32 'MTHS'`, `u16 version (1)`, then 20
//!    bytes per hash.
//! 2. For each wanted file that some server lists, fetch `<base><hex sha1>`
//!    from the least busy of those servers. A server that fails or sends the
//!    wrong content is not asked again for that file.
//! 3. Whatever could not be fetched is then requested from the game server
//!    the usual way. That step is the [`Session`](crate::session::Session)'s,
//!    triggered by [`Msg::Done`].
//!
//! Base URLs are used exactly as announced, with the file name appended
//! directly, so they normally end in `/`.
//!
//! The URLs come from the game server, so this fetches addresses chosen by
//! whoever runs it, as Luanti's client does. Only `http` and `https` are
//! used; responses are size-capped; every file is checked against its
//! announced SHA-1 before it is accepted, so a remote server cannot supply
//! different content. A program that runs bots on a network with services it
//! must not reach should turn this off with
//! [`Config::remote_media`](crate::session::Config::remote_media).
//!
//! Without the `http-media` feature this module still compiles, but
//! [`spawn`] returns `None` and the session falls back to the Luanti
//! protocol.

use tokio::sync::mpsc;
use tokio::task::AbortHandle;

use crate::session::RemoteMediaJob;

/// What the downloader reports.
#[derive(Debug)]
pub enum Msg {
    /// A downloaded file. The session verifies it.
    File {
        /// File name as announced.
        name: String,
        /// Contents.
        data: Vec<u8>,
    },
    /// Nothing more will be fetched.
    Done,
}

/// A running download. Dropping it stops the download.
#[derive(Debug)]
pub struct Handle {
    rx: mpsc::Receiver<Msg>,
    task: AbortHandle,
}

impl Handle {
    /// The next report, or `None` if the downloader ended without saying
    /// [`Msg::Done`] (it was aborted or crashed).
    pub async fn recv(&mut self) -> Option<Msg> {
        self.rx.recv().await
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Starts downloading `job` in the background. `referer` is sent with every
/// request, as Luanti does (`minetest://<address>:<port>`).
///
/// Returns `None` if this build has no HTTP support, in which case the caller
/// should treat the download as finished at once.
#[cfg(feature = "http-media")]
pub fn spawn(job: RemoteMediaJob, referer: String) -> Option<Handle> {
    let (tx, rx) = mpsc::channel(64);
    let task = tokio::spawn(imp::run(job, referer, tx)).abort_handle();
    Some(Handle { rx, task })
}

/// Without the `http-media` feature there is nothing to run.
#[cfg(not(feature = "http-media"))]
pub fn spawn(_job: RemoteMediaJob, _referer: String) -> Option<Handle> {
    None
}

#[cfg(feature = "http-media")]
mod imp {
    use std::collections::HashSet;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use ferris_luanti_proto::compress::MAX_DECOMPRESSED_SIZE;
    use ferris_luanti_proto::message::MediaAnnouncement;
    use reqwest::header::{HeaderMap, HeaderValue, REFERER};
    use tokio::sync::{Semaphore, mpsc};
    use tokio::task::JoinSet;

    use super::Msg;
    use crate::media_cache::{Sha1Digest, hex, sha1_of};
    use crate::session::RemoteMediaJob;

    /// Files fetched at once. Luanti uses at least 84 (`curl_parallel_limit`
    /// raised to 84).
    pub(super) const MAX_PARALLEL: usize = 64;
    /// Largest `index.mth` accepted. Luanti notes 60 000 files would be about
    /// 1.1 MB.
    pub(super) const MAX_INDEX_SIZE: usize = 16 * 1024 * 1024;
    /// Giving up on connecting after this long.
    const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
    /// Giving up on a response that goes quiet for this long. Kept below the
    /// session's join timeout so a dead server falls back to the Luanti
    /// protocol instead of failing the join.
    const READ_TIMEOUT: Duration = Duration::from_secs(15);
    const MAX_REDIRECTS: usize = 5;

    const HASH_SET_SIGNATURE: u32 = 0x4d54_4853; // "MTHS"

    /// Parses an `index.mth` body (`deSerializeHashSet`, verified).
    pub(super) fn parse_hash_set(data: &[u8]) -> Option<HashSet<Sha1Digest>> {
        if data.len() < 6 || data.len() % 20 != 6 {
            return None;
        }
        let signature = u32::from_be_bytes(data[0..4].try_into().ok()?);
        let version = u16::from_be_bytes(data[4..6].try_into().ok()?);
        if signature != HASH_SET_SIGNATURE || version != 1 {
            return None;
        }
        Some(data[6..].as_chunks::<20>().0.iter().copied().collect())
    }

    fn build_client(referer: &str) -> Option<reqwest::Client> {
        let mut headers = HeaderMap::new();
        if let Ok(value) = HeaderValue::from_str(referer) {
            headers.insert(REFERER, value);
        }
        reqwest::Client::builder()
            .user_agent(concat!("ferris-luanti/", env!("CARGO_PKG_VERSION")))
            .default_headers(headers)
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(READ_TIMEOUT)
            .redirect(reqwest::redirect::Policy::limited(MAX_REDIRECTS))
            .build()
            .ok()
    }

    /// Fetches `url`, or `None` on any failure, a non-success status, or a
    /// body over `limit` bytes.
    pub(super) async fn fetch(
        client: &reqwest::Client,
        url: &str,
        limit: usize,
    ) -> Option<Vec<u8>> {
        let mut response = client.get(url).send().await.ok()?;
        if !response.status().is_success() {
            return None;
        }
        if response
            .content_length()
            .is_some_and(|len| len > limit as u64)
        {
            return None;
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.ok()? {
            if body.len() + chunk.len() > limit {
                return None;
            }
            body.extend_from_slice(&chunk);
        }
        Some(body)
    }

    fn is_http(url: &str) -> bool {
        let lower = url.get(..8).unwrap_or(url).to_ascii_lowercase();
        lower.starts_with("http://") || lower.starts_with("https://")
    }

    pub(super) async fn run(job: RemoteMediaJob, referer: String, tx: mpsc::Sender<Msg>) {
        download(job, &referer, &tx).await;
        let _ = tx.send(Msg::Done).await;
    }

    async fn download(job: RemoteMediaJob, referer: &str, tx: &mpsc::Sender<Msg>) {
        let Some(client) = build_client(referer) else {
            return;
        };
        let servers: Vec<String> = job.servers.into_iter().filter(|s| is_http(s)).collect();
        if servers.is_empty() {
            return;
        }

        // 1. every server's index, at once
        let mut indexes = JoinSet::new();
        for (id, base) in servers.iter().enumerate() {
            let client = client.clone();
            let url = format!("{base}index.mth");
            indexes.spawn(async move {
                let set = fetch(&client, &url, MAX_INDEX_SIZE)
                    .await
                    .and_then(|body| parse_hash_set(&body));
                (id, set)
            });
        }
        let mut sets: Vec<Option<HashSet<Sha1Digest>>> = vec![None; servers.len()];
        while let Some(done) = indexes.join_next().await {
            if let Ok((id, set)) = done {
                sets[id] = set;
            }
        }

        // 2. each wanted file from a server that lists it
        let servers = Arc::new(servers);
        let busy: Arc<Vec<AtomicUsize>> =
            Arc::new((0..servers.len()).map(|_| AtomicUsize::new(0)).collect());
        let slots = Arc::new(Semaphore::new(MAX_PARALLEL));
        let mut fetches = JoinSet::new();
        for MediaAnnouncement { name, sha1 } in job.files {
            let candidates: Vec<usize> = (0..servers.len())
                .filter(|&id| sets[id].as_ref().is_some_and(|set| set.contains(&sha1)))
                .collect();
            if candidates.is_empty() {
                continue;
            }
            let Ok(slot) = slots.clone().acquire_owned().await else {
                return;
            };
            // collect finished fetches so the set does not grow without bound
            while fetches.try_join_next().is_some() {}
            let (client, servers, busy, tx) =
                (client.clone(), servers.clone(), busy.clone(), tx.clone());
            fetches.spawn(async move {
                let _slot = slot;
                fetch_file(&client, &servers, &busy, candidates, &name, sha1, &tx).await;
            });
        }
        while fetches.join_next().await.is_some() {}
    }

    /// Tries the candidate servers, least busy first, until one supplies the
    /// file with the right content.
    async fn fetch_file(
        client: &reqwest::Client,
        servers: &[String],
        busy: &[AtomicUsize],
        mut candidates: Vec<usize>,
        name: &str,
        sha1: Sha1Digest,
        tx: &mpsc::Sender<Msg>,
    ) {
        while !candidates.is_empty() {
            let best = candidates
                .iter()
                .enumerate()
                .min_by_key(|&(_, &id)| busy[id].load(Ordering::Relaxed))
                .map_or(0, |(pos, _)| pos);
            let id = candidates.swap_remove(best);
            busy[id].fetch_add(1, Ordering::Relaxed);
            let url = format!("{}{}", servers[id], hex(&sha1));
            let body = fetch(client, &url, MAX_DECOMPRESSED_SIZE).await;
            busy[id].fetch_sub(1, Ordering::Relaxed);
            if let Some(data) = body.filter(|data| sha1_of(data) == sha1) {
                let _ = tx
                    .send(Msg::File {
                        name: name.to_string(),
                        data,
                    })
                    .await;
                return;
            }
        }
    }
}

/// A tiny local HTTP server for tests.
#[cfg(test)]
#[cfg(feature = "http-media")]
pub(crate) mod test_server {
    use std::collections::HashMap;
    use std::sync::Arc;

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use crate::media_cache::{hex, sha1_of};

    /// A minimal HTTP/1.1 server answering GETs from a table of
    /// `path -> body`; any other path is a 404. Returns its base URL.
    pub(crate) async fn serve(routes: HashMap<String, Vec<u8>>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/", listener.local_addr().unwrap());
        let routes = Arc::new(routes);
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    return;
                };
                let routes = routes.clone();
                tokio::spawn(async move {
                    let mut request = Vec::new();
                    let mut buf = [0u8; 1024];
                    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                        match socket.read(&mut buf).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => request.extend_from_slice(&buf[..n]),
                        }
                    }
                    let text = String::from_utf8_lossy(&request);
                    let path = text
                        .lines()
                        .next()
                        .and_then(|l| l.split(' ').nth(1))
                        .unwrap_or("/")
                        .trim_start_matches('/')
                        .to_string();
                    let (status, body) = match routes.get(&path) {
                        Some(body) => ("200 OK", body.clone()),
                        None => ("404 Not Found", b"missing".to_vec()),
                    };
                    let head = format!(
                        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = socket.write_all(head.as_bytes()).await;
                    let _ = socket.write_all(&body).await;
                });
            }
        });
        base
    }

    pub(crate) fn index(files: &[&[u8]]) -> Vec<u8> {
        let mut v = b"MTHS".to_vec();
        v.extend_from_slice(&1u16.to_be_bytes());
        for f in files {
            v.extend_from_slice(&sha1_of(f));
        }
        v
    }

    pub(crate) fn routes(files: &[&[u8]]) -> HashMap<String, Vec<u8>> {
        let mut r = HashMap::new();
        r.insert("index.mth".to_string(), index(files));
        for f in files {
            r.insert(hex(&sha1_of(f)), f.to_vec());
        }
        r
    }
}

#[cfg(test)]
#[cfg(feature = "http-media")]
mod tests {
    use std::collections::HashMap;
    use std::time::Duration;

    use ferris_luanti_proto::message::MediaAnnouncement;
    use tokio::net::TcpListener;

    use super::imp::{fetch, parse_hash_set};
    use super::test_server::{index, routes, serve};
    use super::*;
    use crate::media_cache::{hex, sha1_of};

    fn job(servers: &[&str], files: &[(&str, &[u8])]) -> RemoteMediaJob {
        RemoteMediaJob {
            servers: servers.iter().map(|s| s.to_string()).collect(),
            files: files
                .iter()
                .map(|(name, data)| MediaAnnouncement {
                    name: name.to_string(),
                    sha1: sha1_of(data),
                })
                .collect(),
        }
    }

    /// Runs a job to completion and returns the files it delivered.
    async fn run(job: RemoteMediaJob) -> HashMap<String, Vec<u8>> {
        let mut handle = spawn(job, "minetest://test:30000".into()).unwrap();
        let mut got = HashMap::new();
        let finished = tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                match handle.recv().await {
                    Some(Msg::File { name, data }) => {
                        got.insert(name, data);
                    }
                    Some(Msg::Done) => return true,
                    None => return false,
                }
            }
        })
        .await;
        assert_eq!(finished, Ok(true), "downloader did not finish");
        got
    }

    #[test]
    fn hash_set_parsing_follows_luanti() {
        assert_eq!(parse_hash_set(&index(&[b"a", b"b"])).unwrap().len(), 2);
        assert_eq!(parse_hash_set(&index(&[])).unwrap().len(), 0);
        assert!(parse_hash_set(b"").is_none());
        assert!(
            parse_hash_set(b"MTHS\0\x01x").is_none(),
            "size not 6 mod 20"
        );
        let mut wrong_sig = index(&[b"a"]);
        wrong_sig[0] = b'X';
        assert!(parse_hash_set(&wrong_sig).is_none());
        let mut wrong_version = index(&[b"a"]);
        wrong_version[5] = 2;
        assert!(parse_hash_set(&wrong_version).is_none());
    }

    #[tokio::test]
    async fn downloads_what_a_remote_server_has() {
        let base = serve(routes(&[b"AAA", b"BBBB"])).await;
        let got = run(job(&[&base], &[("a", b"AAA"), ("b", b"BBBB")])).await;
        assert_eq!(got.len(), 2);
        assert_eq!(got["a"], b"AAA");
        assert_eq!(got["b"], b"BBBB");
    }

    #[tokio::test]
    async fn files_the_index_does_not_list_are_not_fetched() {
        // the server has the content but its index omits it
        let mut r = routes(&[b"AAA"]);
        r.insert(hex(&sha1_of(b"CCC")), b"CCC".to_vec());
        let base = serve(r).await;
        let got = run(job(&[&base], &[("a", b"AAA"), ("c", b"CCC")])).await;
        assert_eq!(got.keys().collect::<Vec<_>>(), vec!["a"]);
    }

    #[tokio::test]
    async fn wrong_content_is_rejected_and_another_server_is_tried() {
        // server one lists the file but serves other bytes
        let mut bad = routes(&[b"AAA"]);
        bad.insert(hex(&sha1_of(b"AAA")), b"tampered".to_vec());
        let bad = serve(bad).await;
        let good = serve(routes(&[b"AAA"])).await;
        let got = run(job(&[&bad, &good], &[("a", b"AAA")])).await;
        assert_eq!(got["a"], b"AAA");
        // and with only the bad server, nothing is delivered
        let mut only_bad = routes(&[b"AAA"]);
        only_bad.insert(hex(&sha1_of(b"AAA")), b"tampered".to_vec());
        let only_bad = serve(only_bad).await;
        assert!(run(job(&[&only_bad], &[("a", b"AAA")])).await.is_empty());
    }

    #[tokio::test]
    async fn broken_servers_do_not_hang_or_fail_the_rest() {
        // one dead address (nothing listens), one with a junk index, one good
        let dead = {
            let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
            format!("http://{}/", l.local_addr().unwrap())
        };
        let mut junk = HashMap::new();
        junk.insert("index.mth".to_string(), b"not an index".to_vec());
        let junk = serve(junk).await;
        let good = serve(routes(&[b"AAA"])).await;
        let got = run(job(&[&dead, &junk, &good], &[("a", b"AAA")])).await;
        assert_eq!(got["a"], b"AAA");
    }

    #[tokio::test]
    async fn only_http_and_https_urls_are_used() {
        let got = run(job(
            &["file:///etc/", "ftp://x/", "gopher://x/", "nonsense"],
            &[("a", b"AAA")],
        ))
        .await;
        assert!(got.is_empty());
    }

    #[tokio::test]
    async fn no_servers_or_files_finishes_at_once() {
        assert!(run(job(&[], &[("a", b"AAA")])).await.is_empty());
        let base = serve(routes(&[])).await;
        assert!(run(job(&[&base], &[])).await.is_empty());
    }

    #[tokio::test]
    async fn responses_over_the_limit_are_refused() {
        let base = serve(routes(&[&[7u8; 5000]])).await;
        let client = reqwest::Client::new();
        let url = format!("{base}{}", hex(&sha1_of(&[7u8; 5000])));
        assert_eq!(fetch(&client, &url, 5000).await.unwrap().len(), 5000);
        assert!(fetch(&client, &url, 4999).await.is_none());
        assert!(fetch(&client, &format!("{base}nope"), 100).await.is_none());
    }

    #[tokio::test]
    async fn many_files_download_in_parallel() {
        let contents: Vec<Vec<u8>> = (0..300u32).map(|i| i.to_be_bytes().repeat(50)).collect();
        let refs: Vec<&[u8]> = contents.iter().map(Vec::as_slice).collect();
        let base = serve(routes(&refs)).await;
        let names: Vec<String> = (0..300).map(|i| format!("f{i}")).collect();
        let files: Vec<(&str, &[u8])> = names
            .iter()
            .map(String::as_str)
            .zip(refs.iter().copied())
            .collect();
        let got = run(job(&[&base], &files)).await;
        assert_eq!(got.len(), 300);
        for (name, data) in files {
            assert_eq!(got[name], data);
        }
    }
}
