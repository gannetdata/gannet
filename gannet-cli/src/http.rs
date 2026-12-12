use std::thread::sleep;
use std::time::{Duration, Instant};

use ureq::tls::{RootCerts, TlsConfig};

const RETRIES: u32 = 5;

pub type Answer = ureq::http::Response<ureq::Body>;

pub fn agent() -> ureq::Agent {
    agent_within(Duration::from_secs(30))
}

pub fn agent_within(longest: Duration) -> ureq::Agent {
    let tls = TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build();
    let config = ureq::Agent::config_builder()
        .tls_config(tls)
        .http_status_as_error(false)
        .timeout_global(Some(longest))
        .build();
    config.into()
}

#[derive(Default)]
pub struct Pace(Option<Instant>);

impl Pace {
    pub fn wait(&mut self) {
        if let Some(last) = self.0 {
            sleep(Duration::from_secs(1).saturating_sub(last.elapsed()));
        }
        self.0 = Some(Instant::now());
    }
}

pub fn patiently(mut send: impl FnMut() -> Result<Answer, ureq::Error>) -> Result<Answer, ureq::Error> {
    for _ in 0..RETRIES {
        let answer = send()?;
        if answer.status().as_u16() != 429 {
            return Ok(answer);
        }
        let wait = answer
            .headers()
            .get("retry-after")
            .and_then(|value| value.to_str().ok());
        sleep(Duration::from_secs(
            wait.and_then(|seconds| seconds.parse().ok()).unwrap_or(1),
        ));
    }
    send()
}

#[cfg(test)]
pub mod stand_in {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::thread;

    pub fn serve(answers: Vec<(&'static str, &'static str)>) -> (String, thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            answers
                .into_iter()
                .map(|(status, body)| {
                    let (stream, _) = listener.accept().unwrap();
                    let mut reader = BufReader::new(stream);
                    let (mut request, mut length) = (String::new(), 0);
                    loop {
                        let mut line = String::new();
                        reader.read_line(&mut line).unwrap();
                        if let Some((name, value)) = line.split_once(':')
                            && name.eq_ignore_ascii_case("content-length")
                        {
                            length = value.trim().parse().unwrap();
                        }
                        request.push_str(&line);
                        if line == "\r\n" || line.is_empty() {
                            break;
                        }
                    }
                    let mut sent = vec![0; length];
                    reader.read_exact(&mut sent).unwrap();
                    request.push_str(&String::from_utf8(sent).unwrap());
                    let reply = format!(
                        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    reader.get_mut().write_all(reply.as_bytes()).unwrap();
                    request
                })
                .collect()
        });
        (address, server)
    }
}
