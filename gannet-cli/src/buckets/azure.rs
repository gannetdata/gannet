use std::collections::HashMap;
use std::time::Duration;

use aws_lc_rs::hmac;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chrono::Utc;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};

use crate::http::agent;

const API_VERSION: &str = "2021-08-06";
const TIMEOUT: Duration = Duration::from_secs(300);
const KEPT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~')
    .remove(b'/');

#[derive(Clone, Debug, Default)]
pub struct Options {
    pub connection_string: Option<String>,
    pub container: Option<String>,
}

impl Options {
    pub fn account(&self) -> Result<Account, String> {
        let text = self
            .connection_string
            .as_deref()
            .ok_or("--azure-container-name needs --azure-connection-string (or GANNET_AZURE_CONNECTION_STRING)")?;
        account(text)
    }
}

pub struct Account {
    endpoint: String,
    access: Access,
}

enum Access {
    Key(String, Vec<u8>),
    Signature(String),
}

fn account(text: &str) -> Result<Account, String> {
    let parts: HashMap<String, &str> = text
        .split(';')
        .filter_map(|part| part.split_once('='))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim()))
        .collect();
    let part = |name: &str| parts.get(name).copied().filter(|value| !value.is_empty());
    let wrong = |what: &str| format!("the Azure connection string {what}");
    let name = part("accountname");
    let endpoint = match (part("blobendpoint"), name) {
        (Some(endpoint), _) => endpoint.trim_end_matches('/').to_owned(),
        (None, Some(name)) => {
            let protocol = part("defaultendpointsprotocol").unwrap_or("https");
            let suffix = part("endpointsuffix").unwrap_or("core.windows.net");
            format!("{protocol}://{name}.blob.{suffix}")
        }
        (None, None) => return Err(wrong("names no account")),
    };
    let access = match (part("accountkey"), part("sharedaccesssignature")) {
        (Some(key), _) => {
            let name = name.ok_or_else(|| wrong("has a key but no AccountName"))?;
            let key = STANDARD.decode(key).map_err(|_| wrong("has a broken AccountKey"))?;
            Access::Key(name.to_owned(), key)
        }
        (None, Some(signature)) => Access::Signature(signature.trim_start_matches('?').to_owned()),
        (None, None) => return Err(wrong("has no AccountKey and no SharedAccessSignature")),
    };
    Ok(Account { endpoint, access })
}

pub fn upload(
    account: &Account,
    container: &str,
    name: &str,
    page: &[u8],
    website: bool,
) -> Result<Option<String>, String> {
    let blob = account.address(container, name);
    let headers = [("x-ms-blob-type", "BlockBlob"), ("x-ms-blob-content-type", "text/html")];
    account.put(&blob, &headers, Some(("text/html", page)))?;
    if !website {
        return Ok(None);
    }
    let index = account.address(container, "index.html");
    account.put(&index, &[("x-ms-copy-source", &account.with_signature(&blob))], None)?;
    Ok(Some(index))
}

impl Account {
    fn address(&self, container: &str, name: &str) -> String {
        format!("{}/{container}/{}", self.endpoint, utf8_percent_encode(name, KEPT))
    }

    fn with_signature(&self, address: &str) -> String {
        match &self.access {
            Access::Key(..) => address.to_owned(),
            Access::Signature(signature) => format!("{address}?{signature}"),
        }
    }

    fn put(&self, address: &str, extra: &[(&str, &str)], body: Option<(&str, &[u8])>) -> Result<(), String> {
        let date = Utc::now().format("%a, %d %b %Y %H:%M:%S GMT").to_string();
        let mut headers = vec![("x-ms-date", date.as_str()), ("x-ms-version", API_VERSION)];
        headers.extend_from_slice(extra);
        let mut request = agent()
            .put(self.with_signature(address))
            .config()
            .timeout_global(Some(TIMEOUT))
            .build();
        for (name, value) in &headers {
            request = request.header(*name, *value);
        }
        if let Access::Key(account, key) = &self.access {
            let (kind, length) = body.map_or(("", 0), |(kind, bytes)| (kind, bytes.len()));
            let signed = shared_key(account, key, "PUT", path(address), length, kind, &headers);
            request = request.header("Authorization", signed);
        }
        let answer = match body {
            Some((kind, bytes)) => request.header("Content-Type", kind).send(bytes),
            None => request.send_empty(),
        };
        let mut answer = answer.map_err(|error| self.hidden(&error.to_string()))?;
        let status = answer.status().as_u16();
        if status == 201 || status == 202 {
            return Ok(());
        }
        let text = answer.body_mut().read_to_string().unwrap_or_default();
        let code = text
            .split_once("<Code>")
            .and_then(|(_, rest)| rest.split_once("</Code>"));
        Err(format!("Azure answered {status} {}", code.map_or("", |(code, _)| code)))
    }

    fn hidden(&self, text: &str) -> String {
        match &self.access {
            Access::Key(..) => text.to_owned(),
            Access::Signature(signature) => text.replace(signature, "<signature>"),
        }
    }
}

fn path(address: &str) -> &str {
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    rest.find('/').map_or("/", |start| &rest[start..])
}

fn shared_key(
    account: &str,
    key: &[u8],
    method: &str,
    path: &str,
    length: usize,
    kind: &str,
    headers: &[(&str, &str)],
) -> String {
    let mut ours: Vec<&(&str, &str)> = headers.iter().filter(|(name, _)| name.starts_with("x-ms-")).collect();
    ours.sort();
    let ours: String = ours.iter().map(|(name, value)| format!("{name}:{value}\n")).collect();
    let length = if length == 0 { String::new() } else { length.to_string() };
    let text = format!("{method}\n\n\n{length}\n\n{kind}\n\n\n\n\n\n\n{ours}/{account}{path}");
    let signature = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), text.as_bytes());
    format!("SharedKey {account}:{}", STANDARD.encode(signature.as_ref()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::stand_in::serve;

    const KEY: &str = "bWFkZS11cCBrZXkgZm9yIHRlc3Rz";

    #[test]
    fn reads_a_connection_string() {
        let text =
            format!("DefaultEndpointsProtocol=https;AccountName=acme;AccountKey={KEY};EndpointSuffix=core.windows.net");
        let account = account(&text).unwrap();
        assert_eq!(
            account.address("c", "a b/r.html"),
            "https://acme.blob.core.windows.net/c/a%20b/r.html"
        );
        let signature = super::account("BlobEndpoint=https://x.test/;SharedAccessSignature=?sv=1&sig=a%3D").unwrap();
        assert_eq!(signature.with_signature("u"), "u?sv=1&sig=a%3D");
        for wrong in [
            "",
            "AccountName=acme",
            "AccountKey=abc",
            "AccountName=acme;AccountKey=!!",
        ] {
            assert!(super::account(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn signs_as_microsofts_library_does() {
        let text = include_str!("../../tests/fixtures/azure_signatures.json");
        let fixture: serde_json::Value = serde_json::from_str(text).unwrap();
        let name = fixture["account"].as_str().unwrap();
        let key = STANDARD.decode(fixture["key"].as_str().unwrap()).unwrap();
        for request in fixture["requests"].as_array().unwrap() {
            let headers: Vec<(&str, &str)> = request["headers"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(name, value)| (name.as_str(), value.as_str().unwrap()))
                .collect();
            let path = request["path"].as_str().unwrap();
            let length = request["length"].as_u64().unwrap() as usize;
            let kind = request["kind"].as_str().unwrap();
            let got = shared_key(name, &key, "PUT", path, length, kind, &headers);
            assert_eq!(got, request["authorization"].as_str().unwrap(), "{path}");
        }
    }

    #[test]
    fn uploads_and_copies_to_the_index() {
        let (at, server) = serve(vec![("201 Created", ""), ("202 Accepted", "")]);
        let account = account(&format!("AccountName=acme;AccountKey={KEY};BlobEndpoint={at}/acme")).unwrap();
        let link = upload(&account, "reports", "r.html", b"<html>", true).unwrap();
        assert_eq!(link, Some(format!("{at}/acme/reports/index.html")));
        let requests = server.join().unwrap();
        assert!(requests[0].starts_with("PUT /acme/reports/r.html "), "{}", requests[0]);
        assert!(requests[0].contains("x-ms-blob-type: BlockBlob") && requests[0].ends_with("<html>"));
        assert!(requests[0].contains("authorization: SharedKey acme:"));
        assert!(
            requests[1].starts_with("PUT /acme/reports/index.html "),
            "{}",
            requests[1]
        );
        assert!(requests[1].contains(&format!("x-ms-copy-source: {at}/acme/reports/r.html")));
        assert!(requests[1].contains("content-length: 0") && !requests[1].contains("content-type"));
    }

    #[test]
    fn keeps_a_signature_out_of_the_link_and_the_errors() {
        let denied = "<Error><Code>AuthenticationFailed</Code></Error>";
        let (at, server) = serve(vec![
            ("201 Created", ""),
            ("202 Accepted", ""),
            ("403 Forbidden", denied),
        ]);
        let account = account(&format!("BlobEndpoint={at};SharedAccessSignature=sig=SECRET")).unwrap();
        let link = upload(&account, "reports", "r.html", b"x", true).unwrap().unwrap();
        assert!(!link.contains("SECRET"), "{link}");
        let error = upload(&account, "reports", "r.html", b"x", false).unwrap_err();
        assert_eq!(error, "Azure answered 403 AuthenticationFailed");
        let requests = server.join().unwrap();
        assert!(
            requests[0].starts_with("PUT /reports/r.html?sig=SECRET "),
            "{}",
            requests[0]
        );
    }
}
