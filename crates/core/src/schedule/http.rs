use super::{
    RemoteError, ScheduleWeek, Target, TargetType, WeekKey, WeekStart, parse_search, parse_week,
    should_query_server,
    wire::{SEARCH_LIMIT, WEEK_LIMIT},
};
use reqwest::{Client, Url};
use std::collections::HashSet;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const ORIGIN: &str = "https://ts.mpei.ru/api/";
const MAX_QUERY_CHARS: usize = 256;

/// Pin the origin, preserve Unicode via query encoding, and never query the
/// legacy personal category unless explicitly selected.
pub fn search_urls(
    query: &str,
    kind: Option<TargetType>,
) -> Result<Vec<(TargetType, Url)>, RemoteError> {
    let query = query.trim();
    if query.chars().count() > MAX_QUERY_CHARS {
        return Err(RemoteError::InvalidQuery);
    }
    if !should_query_server(query, kind) {
        return Ok(Vec::new());
    }
    let kinds = kind
        .as_ref()
        .map_or(TargetType::PRIMARY.as_slice(), std::slice::from_ref);
    Ok(kinds
        .iter()
        .map(|kind| {
            let mut url = Url::parse(ORIGIN).expect("fixed schedule origin");
            url.path_segments_mut()
                .expect("fixed hierarchical origin")
                .pop_if_empty()
                .push("search");
            url.query_pairs_mut()
                .append_pair("term", query)
                .append_pair("type", kind.api_name());
            (*kind, url)
        })
        .collect())
}

pub fn week_url(key: WeekKey) -> Result<Url, RemoteError> {
    if key.target.id <= 0 {
        return Err(RemoteError::InvalidQuery);
    }
    let mut url = Url::parse(ORIGIN).expect("fixed schedule origin");
    url.path_segments_mut()
        .expect("fixed hierarchical origin")
        .pop_if_empty()
        .extend([
            "schedule",
            key.target.kind.api_name(),
            &key.target.id.to_string(),
        ]);
    url.query_pairs_mut()
        .append_pair("start", &wire_date(key.week.date()))
        .append_pair("finish", &wire_date(key.week.sunday()))
        .append_pair("lng", "1");
    Ok(url)
}

fn wire_date(date: time::Date) -> String {
    format!(
        "{:04}.{:02}.{:02}",
        date.year(),
        u8::from(date.month()),
        date.day()
    )
}

/// Unauthenticated MPEI timetable transport. Instantiate lazily, then reuse on
/// the application's shared async runtime. Dropping a future cancels its work.
pub struct ScheduleHttp {
    client: Client,
}

impl ScheduleHttp {
    pub fn new() -> Result<Self, RemoteError> {
        let client = Client::builder()
            // BARS diagnostic Cargo features are unified for reqwest. Keep
            // Schedule on HTTP/1.x and avoid advertising or decoding gzip.
            .http1_only()
            .no_gzip()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(10))
            .user_agent("MPEI-Lite-Win/0.1")
            .build()
            .map_err(|_| RemoteError::Unavailable)?;
        Ok(Self { client })
    }

    pub async fn search(
        &self,
        query: &str,
        kind: Option<TargetType>,
    ) -> Result<Vec<Target>, RemoteError> {
        let mut urls = search_urls(query, kind)?.into_iter();
        match (urls.next(), urls.next(), urls.next()) {
            (None, None, None) => Ok(Vec::new()),
            (Some(one), None, None) => self.search_one(one).await,
            (Some(one), Some(two), Some(three)) => {
                let (one, two, three) = tokio::join!(
                    self.search_one(one),
                    self.search_one(two),
                    self.search_one(three)
                );
                merge_search([one, two, three])
            }
            _ => unreachable!("query builder returns zero, one or three URLs"),
        }
    }

    pub async fn load_week(
        &self,
        target: Target,
        week: WeekStart,
    ) -> Result<ScheduleWeek, RemoteError> {
        if !target.usable() {
            return Err(RemoteError::InvalidQuery);
        }
        let url = week_url(WeekKey {
            target: target.key(),
            week,
        })?;
        let data = self.get(url, WEEK_LIMIT).await?;
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        parse_week(&data, target, week, crate::millis(now))
    }

    async fn search_one(&self, (kind, url): (TargetType, Url)) -> Result<Vec<Target>, RemoteError> {
        let body = self.get(url, SEARCH_LIMIT).await?;
        parse_search(&body, kind)
    }

    async fn get(&self, url: Url, limit: usize) -> Result<Vec<u8>, RemoteError> {
        let first = self.get_once(url.clone(), limit).await;
        if matches!(
            first,
            Err(RemoteError::Unavailable | RemoteError::Http(500..=599))
        ) {
            tokio::time::sleep(Duration::from_millis(200)).await;
            self.get_once(url, limit).await
        } else {
            first
        }
    }

    async fn get_once(&self, url: Url, limit: usize) -> Result<Vec<u8>, RemoteError> {
        let response = self
            .client
            .get(url)
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(|_| RemoteError::Unavailable)?;
        read_response(response, limit).await
    }
}

async fn read_response(
    mut response: reqwest::Response,
    limit: usize,
) -> Result<Vec<u8>, RemoteError> {
    if !response.status().is_success() {
        return Err(RemoteError::Http(response.status().as_u16()));
    }
    if response
        .content_length()
        .is_some_and(|size| size > limit as u64)
    {
        return Err(RemoteError::Oversized);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| RemoteError::Unavailable)?
    {
        if chunk.len() > limit - bytes.len() {
            return Err(RemoteError::Oversized);
        }
        bytes.extend(chunk);
    }
    Ok(bytes)
}

fn merge_search(
    results: [Result<Vec<Target>, RemoteError>; 3],
) -> Result<Vec<Target>, RemoteError> {
    let mut seen = HashSet::new();
    let mut targets = Vec::new();
    let mut first_error = None;
    let mut any_success = false;
    for result in results {
        match result {
            Ok(items) => {
                any_success = true;
                targets.extend(items.into_iter().filter(|target| seen.insert(target.key())));
            }
            Err(error) => {
                first_error.get_or_insert(error);
            }
        }
    }
    if !any_success {
        return Err(first_error.unwrap_or(RemoteError::Unavailable));
    }
    targets.sort_by(|a, b| (&a.kind, &a.name).cmp(&(&b.kind, &b.name)));
    Ok(targets)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn merges_partial_results_and_distinguishes_empty_success_from_failure() {
        let target = Target {
            id: 1,
            name: "Synthetic group".into(),
            description: String::new(),
            kind: TargetType::Group,
        };
        let success = Ok(vec![target.clone(), target.clone()]);
        let failure = Err(RemoteError::Http(503));
        assert_eq!(
            merge_search([failure.clone(), success, Ok(vec![target.clone()])]).unwrap(),
            [target]
        );
        assert!(
            merge_search([failure.clone(), Ok(vec![]), failure.clone()])
                .unwrap()
                .is_empty()
        );
        assert_eq!(
            merge_search([
                failure,
                Err(RemoteError::Unavailable),
                Err(RemoteError::InvalidPayload)
            ]),
            Err(RemoteError::Http(503))
        );
    }

    #[tokio::test]
    async fn checks_http_status_and_bounds_chunked_body() {
        async fn response(reply: &'static [u8]) -> reqwest::Response {
            let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}", socket.local_addr().unwrap());
            let server = std::thread::spawn(move || {
                let (mut stream, _) = socket.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                stream
                    .set_write_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    let mut byte = [0];
                    stream.read_exact(&mut byte).unwrap();
                    request.push(byte[0]);
                    assert!(request.len() < 8192);
                }
                stream.write_all(reply).unwrap();
            });
            let client = Client::builder()
                .no_proxy()
                .timeout(Duration::from_secs(5))
                .build()
                .unwrap();
            let response = client.get(url).send().await.unwrap();
            server.join().unwrap();
            response
        }
        let r = response(
            b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        )
        .await;
        assert_eq!(read_response(r, 8).await, Err(RemoteError::Http(503)));
        let r = response(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n4\r\nabcd\r\n4\r\nefgh\r\n0\r\n\r\n").await;
        assert_eq!(read_response(r, 7).await, Err(RemoteError::Oversized));
    }
}
