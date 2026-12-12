use aws_config::{BehaviorVersion, Region, SdkConfig};
use aws_sdk_s3::Client;
use aws_sdk_s3::config::{Builder, Credentials};
use aws_sdk_s3::error::{ProvideErrorMetadata, SdkError};
use aws_sdk_s3::primitives::ByteStream;
use aws_sdk_s3::types::{IndexDocument, ObjectCannedAcl, WebsiteConfiguration};

use super::{file_name, wait_for};

const DEFAULT_REGION: &str = "us-east-1";
const DASHED: &[&str] = &[
    "us-east-1",
    "us-west-1",
    "us-west-2",
    "ap-southeast-1",
    "ap-southeast-2",
    "ap-northeast-1",
    "eu-west-1",
    "sa-east-1",
    "us-gov-west-1",
];

#[derive(Clone, Debug, Default)]
pub struct Options {
    pub bucket: Option<String>,
    pub acl: Option<String>,
    pub endpoint: Option<String>,
    pub profile: Option<String>,
    pub region: Option<String>,
    pub access_key: Option<String>,
    pub secret_key: Option<String>,
    pub session_token: Option<String>,
}

pub fn upload(
    options: &Options,
    bucket: &str,
    key: &str,
    page: &[u8],
    website: bool,
    report_url: Option<&str>,
) -> Result<Option<String>, String> {
    wait_for(async {
        let found = found(options).await;
        let region = found
            .region()
            .map_or(DEFAULT_REGION, |region| region.as_ref())
            .to_owned();
        let mut client = client(options, &found, &region);
        if let Err(error) = put(&client, options, bucket, key, page).await {
            let other = error
                .raw_response()
                .and_then(|answer| answer.headers().get("x-amz-bucket-region"))
                .filter(|&other| other != region);
            let Some(other) = other.map(str::to_owned) else {
                return Err(why(&error));
            };
            client = self::client(options, &found, &other);
            put(&client, options, bucket, key, page)
                .await
                .map_err(|error| why(&error))?;
        }
        if !website {
            return Ok(None);
        }

        let index = IndexDocument::builder()
            .suffix(file_name(key))
            .build()
            .map_err(|error| error.to_string())?;
        client
            .put_bucket_website()
            .bucket(bucket)
            .website_configuration(WebsiteConfiguration::builder().index_document(index).build())
            .send()
            .await
            .map_err(|error| why(&error))?;
        if let Some(url) = report_url {
            return Ok(Some(url.to_owned()));
        }
        match client.get_bucket_location().bucket(bucket).send().await {
            Ok(answer) => {
                let region = answer.location_constraint().map(|region| region.as_str());
                Ok(Some(website_url(bucket, region)))
            }
            Err(error) => {
                eprintln!("Unable to get bucket website URL: {}", why(&error));
                Ok(None)
            }
        }
    })
}

async fn found(options: &Options) -> SdkConfig {
    let mut loader = aws_config::defaults(BehaviorVersion::latest());
    if let Some(profile) = &options.profile {
        loader = loader.profile_name(profile);
    }
    if let Some(region) = &options.region {
        loader = loader.region(Region::new(region.clone()));
    }
    if let (Some(id), Some(secret)) = (&options.access_key, &options.secret_key) {
        let token = options.session_token.clone();
        loader = loader.credentials_provider(Credentials::new(id, secret, token, None, "gannet"));
    }
    loader.load().await
}

fn client(options: &Options, found: &SdkConfig, region: &str) -> Client {
    let mut config = Builder::from(found).region(Region::new(region.to_owned()));
    if let Some(endpoint) = &options.endpoint {
        config = config.endpoint_url(endpoint).force_path_style(true);
    }
    Client::from_conf(config.build())
}

async fn put(
    client: &Client,
    options: &Options,
    bucket: &str,
    key: &str,
    page: &[u8],
) -> Result<(), Box<SdkError<aws_sdk_s3::operation::put_object::PutObjectError>>> {
    client
        .put_object()
        .bucket(bucket)
        .key(key)
        .content_type("text/html")
        .set_acl(options.acl.as_deref().map(ObjectCannedAcl::from))
        .body(ByteStream::from(page.to_vec()))
        .send()
        .await
        .map(|_| ())
        .map_err(Box::new)
}

fn why<E>(error: &SdkError<E>) -> String
where
    E: ProvideErrorMetadata + std::error::Error + 'static,
{
    match (error.code(), error.message()) {
        (Some(code), Some(message)) => format!("{code}: {message}"),
        (Some(code), None) => code.to_owned(),
        _ => {
            let mut text = error.to_string();
            let mut cause = std::error::Error::source(error);
            while let Some(next) = cause {
                text = format!("{text}: {next}");
                cause = next.source();
            }
            text
        }
    }
}

fn website_url(bucket: &str, region: Option<&str>) -> String {
    let region = region.filter(|region| !region.is_empty()).unwrap_or(DEFAULT_REGION);
    let dash = if DASHED.contains(&region) { '-' } else { '.' };
    format!("http://{bucket}.s3-website{dash}{region}.amazonaws.com")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::stand_in::serve;

    fn options(endpoint: &str) -> Options {
        Options {
            endpoint: Some(endpoint.to_owned()),
            region: Some("us-east-1".into()),
            access_key: Some("made-up".into()),
            secret_key: Some("made-up".into()),
            ..Options::default()
        }
    }

    #[test]
    fn uploads_and_makes_it_the_buckets_web_page() {
        const LOCATION: &str = "<LocationConstraint>eu-central-1</LocationConstraint>";
        let (at, server) = serve(vec![("200 OK", ""), ("200 OK", ""), ("200 OK", LOCATION)]);
        let link = upload(&options(&at), "reports", "team/r.html", b"<html>", true, None).unwrap();
        assert_eq!(
            link.as_deref(),
            Some("http://reports.s3-website.eu-central-1.amazonaws.com")
        );
        let requests = server.join().unwrap();
        assert!(requests[0].starts_with("PUT /reports/team/r.html"), "{}", requests[0]);
        assert!(requests[0].contains("content-type: text/html") && requests[0].contains("<html>"));
        assert!(requests[1].starts_with("PUT /reports/?website"), "{}", requests[1]);
        assert!(requests[1].contains("<Suffix>r.html</Suffix>"));
    }

    #[test]
    fn follows_a_bucket_to_its_region_and_says_why_it_failed() {
        const MOVED: &str = "<Error><Code>PermanentRedirect</Code><Message>elsewhere</Message></Error>";
        const DENIED: &str = "<Error><Code>AccessDenied</Code><Message>no</Message></Error>";
        let moved = "301 Moved Permanently\r\nx-amz-bucket-region: eu-west-1";
        let (at, server) = serve(vec![(moved, MOVED), ("200 OK", "")]);
        assert_eq!(upload(&options(&at), "reports", "r.html", b"x", false, None), Ok(None));
        let requests = server.join().unwrap();
        assert!(requests[1].contains("/eu-west-1/s3/aws4_request"), "{}", requests[1]);

        let (at, server) = serve(vec![("403 Forbidden", DENIED)]);
        let error = upload(&options(&at), "reports", "r.html", b"x", false, None).unwrap_err();
        server.join().unwrap();
        assert_eq!(error, "AccessDenied: no");
    }

    #[test]
    fn names_a_buckets_website() {
        assert_eq!(website_url("b", None), "http://b.s3-website-us-east-1.amazonaws.com");
        assert_eq!(
            website_url("b", Some("eu-west-1")),
            "http://b.s3-website-eu-west-1.amazonaws.com"
        );
        assert_eq!(
            website_url("b", Some("eu-west-2")),
            "http://b.s3-website.eu-west-2.amazonaws.com"
        );
    }
}
