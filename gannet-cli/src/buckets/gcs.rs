use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use google_cloud_auth::credentials::service_account::{self, AccessSpecifier};
use google_cloud_auth::credentials::{Builder, CacheableResource};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::Value;

use super::{index_beside, wait_for};
use crate::http::{Answer, agent};

const API: &str = "https://storage.googleapis.com";
const SCOPE: &str = "https://www.googleapis.com/auth/devstorage.read_write";
const TIMEOUT_SECONDS: u64 = 60;
const KEPT: &AsciiSet = &NON_ALPHANUMERIC.remove(b'-').remove(b'.').remove(b'_').remove(b'~');

#[derive(Clone, Debug, Default)]
pub struct Options {
    pub bucket: Option<String>,
    pub key_file: Option<PathBuf>,
    pub timeout_seconds: Option<u64>,
}

type Headers = Vec<(String, String)>;

pub fn upload(
    options: &Options,
    bucket: &str,
    name: &str,
    page: &[u8],
    website: bool,
    report_url: Option<&str>,
) -> Result<Option<String>, String> {
    let headers = signed_in(options.key_file.as_deref())?;
    let timeout = Duration::from_secs(options.timeout_seconds.unwrap_or(TIMEOUT_SECONDS));
    put(API, &headers, bucket, name, page, website, timeout)?;
    if !website {
        return Ok(None);
    }
    let own = || format!("{API}/{bucket}/{}", index_beside(name));
    Ok(Some(report_url.map_or_else(own, str::to_owned)))
}

fn signed_in(key_file: Option<&Path>) -> Result<Headers, String> {
    let failed = |error: &dyn std::fmt::Display| format!("cannot sign in to Google: {error}");
    wait_for(async {
        let credentials = match key_file {
            Some(path) => {
                let text =
                    fs::read_to_string(path).map_err(|error| format!("cannot read {}: {error}", path.display()))?;
                let key: Value = serde_json::from_str(&text).map_err(|error| failed(&error))?;
                service_account::Builder::new(key)
                    .with_access_specifier(AccessSpecifier::from_scopes([SCOPE]))
                    .build()
            }
            None => Builder::default().with_scopes([SCOPE]).build(),
        }
        .map_err(|error| failed(&error))?;
        let headers = credentials
            .headers(http::Extensions::new())
            .await
            .map_err(|error| failed(&error))?;
        let CacheableResource::New { data, .. } = headers else {
            return Err(failed(&"no sign-in was given"));
        };
        let pairs = data.iter().filter_map(|(name, value)| {
            let value = value.to_str().ok()?;
            Some((name.as_str().to_owned(), value.to_owned()))
        });
        Ok(pairs.collect())
    })
}

fn put(
    api: &str,
    headers: &Headers,
    bucket: &str,
    name: &str,
    page: &[u8],
    website: bool,
    timeout: Duration,
) -> Result<(), String> {
    let agent = agent();
    let post = |address: String, kind: &str, body: &[u8]| {
        let mut request = agent.post(&address).config().timeout_global(Some(timeout)).build();
        for (name, value) in headers {
            request = request.header(name, value);
        }
        let answer = request.header("Content-Type", kind).send(body);
        accepted(answer.map_err(|error| error.to_string())?)
    };
    let part = |text: &str| utf8_percent_encode(text, KEPT).to_string();
    let (bucket, object) = (part(bucket), part(name));
    let address = format!("{api}/upload/storage/v1/b/{bucket}/o?uploadType=media&name={object}");
    post(address, "text/html", page)?;
    if website {
        let index = part(&index_beside(name));
        let address = format!("{api}/storage/v1/b/{bucket}/o/{object}/copyTo/b/{bucket}/o/{index}");
        post(address, "application/json", b"{}")?;
    }
    Ok(())
}

fn accepted(mut answer: Answer) -> Result<(), String> {
    let status = answer.status().as_u16();
    if status == 200 {
        return Ok(());
    }
    let text = answer.body_mut().read_to_string().unwrap_or_default();
    let said: Value = serde_json::from_str(&text).unwrap_or_default();
    let reason = said["error"]["message"].as_str().unwrap_or(&text);
    let reason: String = reason.chars().take(300).collect();
    Err(format!("Google answered {status} {reason}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::stand_in::serve;

    fn headers() -> Headers {
        vec![("authorization".into(), "Bearer made-up".into())]
    }

    #[test]
    fn uploads_and_copies_to_the_index() {
        let (at, server) = serve(vec![("200 OK", "{}"), ("200 OK", "{}")]);
        let wait = Duration::from_secs(5);
        put(&at, &headers(), "reports", "team/r 1.html", b"<html>", true, wait).unwrap();
        let requests = server.join().unwrap();
        let upload = "POST /upload/storage/v1/b/reports/o?uploadType=media&name=team%2Fr%201.html ";
        assert!(requests[0].starts_with(upload), "{}", requests[0]);
        assert!(requests[0].contains("authorization: Bearer made-up") && requests[0].ends_with("<html>"));
        let copy = "POST /storage/v1/b/reports/o/team%2Fr%201.html/copyTo/b/reports/o/team%2Findex.html ";
        assert!(requests[1].starts_with(copy), "{}", requests[1]);
    }

    #[test]
    fn says_what_google_says() {
        let (at, server) = serve(vec![("403 Forbidden", r#"{"error":{"message":"no access"}}"#)]);
        let error = put(
            &at,
            &headers(),
            "reports",
            "r.html",
            b"x",
            false,
            Duration::from_secs(5),
        )
        .unwrap_err();
        server.join().unwrap();
        assert_eq!(error, "Google answered 403 no access");
    }
}
