mod azure;
mod gcs;
mod s3;

use std::error::Error;
use std::path::{Path, PathBuf};
use std::{env, fs};

#[derive(Clone, Debug, Default)]
pub struct Buckets {
    s3: s3::Options,
    gcs: gcs::Options,
    azure: azure::Options,
    pub file_path: Option<String>,
    update_website: bool,
    report_url: Option<String>,
}

impl Buckets {
    pub fn set(&mut self, name: &str, value: &str) -> Result<bool, String> {
        let text = Some(value.to_owned()).filter(|value| !value.is_empty());
        match name {
            "--s3-bucket-name" => self.s3.bucket = text,
            "--s3-acl" => self.s3.acl = text,
            "--s3-endpoint-url" => self.s3.endpoint = text,
            "--aws-profile-name" => self.s3.profile = text,
            "--aws-region-name" => self.s3.region = text,
            "--aws-access-key-id" => self.s3.access_key = text,
            "--aws-secret-access-key" => self.s3.secret_key = text,
            "--aws-session-token" => self.s3.session_token = text,
            "--gcs-bucket-name" => self.gcs.bucket = text,
            "--google-service-account-path" => self.gcs.key_file = text.map(PathBuf::from),
            "--gcs-timeout-limit" => {
                let seconds = value
                    .parse()
                    .map_err(|_| format!("{name} must be a whole number, not {value}"))?;
                self.gcs.timeout_seconds = Some(seconds);
            }
            "--azure-connection-string" => self.azure.connection_string = text,
            "--azure-container-name" => self.azure.container = text,
            "--bucket-file-path" => self.file_path = text,
            "--report-url" => self.report_url = text,
            "--update-bucket-website" => {
                self.update_website = value
                    .parse()
                    .map_err(|_| format!("{name} must be true or false, not {value}"))?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    pub fn read_environment(&mut self) {
        let given = || {
            env::var("GANNET_AZURE_CONNECTION_STRING")
                .ok()
                .filter(|text| !text.is_empty())
        };
        self.azure.connection_string = self.azure.connection_string.take().or_else(given);
    }

    pub fn any(&self) -> bool {
        self.gcs.bucket.is_some() || self.s3.bucket.is_some() || self.azure.container.is_some()
    }

    pub fn check(&self) -> Result<(), String> {
        if self.s3.bucket.is_some() && self.s3.access_key.is_some() != self.s3.secret_key.is_some() {
            return Err("give both --aws-access-key-id and --aws-secret-access-key, or neither".into());
        }
        if self.azure.container.is_some() {
            self.azure.account()?;
        }
        Ok(())
    }

    pub fn upload(&self, page: &Path) -> Result<Option<String>, Box<dyn Error>> {
        let content = fs::read(page).map_err(|error| format!("cannot read {}: {error}", page.display()))?;
        let file = page
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("gannet_report.html");
        let name = self.file_path.as_deref().unwrap_or(file);
        let (website, url) = (self.update_website, self.report_url.as_deref());
        let mut link = None;
        if let Some(bucket) = &self.gcs.bucket {
            println!("Uploading to GCS bucket \"{bucket}\"");
            link = gcs::upload(&self.gcs, bucket, name, &content, website, url)
                .map_err(|error| format!("could not upload to Google Cloud Storage: {error}"))?;
            self.done("Uploaded report to GCS.", "GCS bucket's");
        }
        if let Some(bucket) = &self.s3.bucket {
            println!("Uploading to S3 bucket \"{bucket}\"");
            link = s3::upload(&self.s3, bucket, name, &content, website, url)
                .map_err(|error| format!("could not upload to S3: {error}"))?;
            self.done("Uploaded report to S3.", "S3 bucket's");
        }
        if let Some(container) = &self.azure.container {
            println!("Uploading to Azure container \"{container}\"");
            link = azure::upload(&self.azure.account()?, container, name, &content, website)
                .map_err(|error| format!("could not upload to Azure: {error}"))?;
            self.done("Uploaded report to Azure blob storage.", "Azure container's");
        }
        Ok(link)
    }

    fn done(&self, uploaded: &str, place: &str) {
        println!("{uploaded}");
        if self.update_website {
            println!("Updated {place} website.");
        }
    }
}

pub fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn index_beside(path: &str) -> String {
    match path.rsplit_once('/') {
        Some((folder, _)) if !folder.is_empty() => format!("{folder}/index.html"),
        _ => "index.html".into(),
    }
}

fn wait_for<T>(work: impl Future<Output = Result<T, String>>) -> Result<T, String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?;
    runtime.block_on(work)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_only_its_own_options() {
        let mut buckets = Buckets::default();
        assert_eq!(buckets.set("--days-back", "3"), Ok(false));
        assert!(!buckets.any());
        assert_eq!(buckets.set("--gcs-bucket-name", "reports"), Ok(true));
        assert!(buckets.any() && buckets.check().is_ok());
        assert!(buckets.set("--update-bucket-website", "yes").is_err());
        buckets.set("--s3-bucket-name", "reports").unwrap();
        buckets.set("--aws-access-key-id", "made-up").unwrap();
        assert!(buckets.check().is_err(), "no secret key");
        let mut azure = Buckets::default();
        azure.set("--azure-container-name", "reports").unwrap();
        assert!(azure.check().is_err(), "no connection string");
    }

    #[test]
    fn finds_the_names_in_a_path() {
        assert_eq!(file_name("team/data/report.html"), "report.html");
        assert_eq!(index_beside("team/data/report.html"), "team/data/index.html");
        assert_eq!(index_beside("report.html"), "index.html");
    }
}
