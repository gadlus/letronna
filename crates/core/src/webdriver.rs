//! Local Safari WebDriver transport.
//!
//! The driver and session are owned by this process; neither is reused. The
//! endpoint is always IPv4 loopback, with proxies and redirects disabled.

use reqwest::blocking::Client;
use reqwest::{Method, Url};
use serde_json::{json, Value};
use std::io::Read;
use std::net::{Ipv4Addr, TcpListener};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
const MAX_RESPONSE: u64 = 16 * 1024 * 1024;

struct Transport {
    client: Client,
    base: Url,
}

impl Transport {
    fn new(port: u16, timeout: Duration) -> Result<Self, String> {
        if port == 0 {
            return Err("WebDriver port must not be zero".into());
        }
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(timeout)
            .build()
            .map_err(|e| format!("Could not create WebDriver client: {e}"))?;
        let base = Url::parse(&format!("http://127.0.0.1:{port}/"))
            .map_err(|e| format!("Invalid WebDriver endpoint: {e}"))?;
        Ok(Self { client, base })
    }

    // Segments, not a caller-supplied URL, keep every request on loopback.
    fn request(
        &self,
        method: Method,
        segments: &[&str],
        body: Option<&Value>,
    ) -> Result<Value, String> {
        let mut url = self.base.clone();
        {
            let mut path = url
                .path_segments_mut()
                .map_err(|_| "Invalid WebDriver endpoint")?;
            path.clear();
            for segment in segments {
                // Dot segments are normalized by URL implementations, not data.
                if segment.is_empty() || *segment == "." || *segment == ".." {
                    return Err("Invalid WebDriver path segment".into());
                }
                path.push(segment);
            }
        }
        let mut request = self.client.request(method, url);
        if let Some(body) = body {
            request = request.json(body);
        }
        let response = request
            .send()
            .map_err(|e| format!("WebDriver request failed: {e}"))?;
        let status = response.status();
        let mut bytes = Vec::new();
        response
            .take(MAX_RESPONSE + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("Could not read WebDriver response: {e}"))?;
        if bytes.len() as u64 > MAX_RESPONSE {
            return Err("WebDriver response is too large".into());
        }
        let envelope: Value = serde_json::from_slice(&bytes)
            .map_err(|e| format!("Invalid WebDriver response (HTTP {status}): {e}"))?;
        let value = envelope
            .get("value")
            .ok_or_else(|| "WebDriver response has no value".to_string())?;
        if !status.is_success() || value.get("error").and_then(Value::as_str).is_some() {
            let error = value
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("unknown error");
            let message = value.get("message").and_then(Value::as_str).unwrap_or("");
            return Err(format!("WebDriver {error} (HTTP {status}): {message}"));
        }
        Ok(value.clone())
    }
}

/// Owns the safaridriver process and, once created, its sole session.
pub(crate) struct SafariDriver {
    transport: Transport,
    child: Child,
    session: Option<String>,
}

impl SafariDriver {
    pub(crate) fn start() -> Result<Self, String> {
        Self::start_program("/usr/bin/safaridriver")
    }

    fn start_program(program: &str) -> Result<Self, String> {
        // Like the local CDP endpoint, this trusts local peers. The reservation
        // must be released before safaridriver binds: another local process can
        // win that race and impersonate the endpoint. A status probe and child
        // liveness check do not authenticate its owner.
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .map_err(|e| format!("Could not reserve WebDriver port: {e}"))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        drop(listener);
        let transport = Transport::new(port, Duration::from_millis(500))?;
        let child = Command::new(program)
            .args(["--port", &port.to_string()])
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
            .spawn().map_err(|e| format!("Could not start safaridriver: {e}"))?;
        let mut driver = Self { transport, child, session: None };
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(status) = driver.child.try_wait().map_err(|e| format!("Could not check safaridriver: {e}"))? {
                return Err(format!("safaridriver exited during startup: {status}"));
            }
            if driver.transport.request(Method::GET, &["status"], None)
                .ok().and_then(|value| value.get("ready").and_then(Value::as_bool)) == Some(true) {
                if let Some(status) = driver.child.try_wait().map_err(|e| format!("Could not check safaridriver: {e}"))? {
                    return Err(format!("safaridriver exited during startup: {status}"));
                }
                driver.transport = Transport::new(port, Duration::from_secs(60))?;
                return Ok(driver);
            }
            if Instant::now() >= deadline {
                return Err("safaridriver did not become ready".into());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    pub(crate) fn create_session(&mut self) -> Result<&str, String> {
        if self.session.is_some() {
            return Err("WebDriver session already exists".into());
        }
        let value = self.transport.request(
            Method::POST,
            &["session"],
            Some(&json!({
                "capabilities": {"alwaysMatch": {"browserName": "safari", "unhandledPromptBehavior": "dismiss"}}
            })),
        )?;
        let id = value
            .get("sessionId")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty() && *id != "." && *id != "..")
            .ok_or_else(|| "WebDriver did not return a valid session id".to_string())?;
        self.session = Some(id.to_owned());
        Ok(self.session.as_deref().unwrap())
    }

    pub(crate) fn command(
        &self,
        method: Method,
        path: &[&str],
        body: Option<&Value>,
    ) -> Result<Value, String> {
        let id = self.session.as_deref().ok_or("No WebDriver session")?;
        let mut segments = vec!["session", id];
        segments.extend_from_slice(path);
        self.transport.request(method, &segments, body)
    }

    fn close_session(&mut self) -> Result<(), String> {
        if self.session.is_some() {
            self.command(Method::DELETE, &[], None)?;
            self.session = None;
        }
        Ok(())
    }
}

impl Drop for SafariDriver {
    fn drop(&mut self) {
        // Teardown must not block for the full command timeout.
        if let Ok(short) = Transport::new(
            self.transport.base.port().unwrap_or(0),
            Duration::from_millis(500),
        ) {
            self.transport = short;
            let _ = self.close_session();
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{Ipv4Addr, TcpListener};
    use std::thread;

    #[test]
    fn startup_reports_missing_driver() {
        let error = match SafariDriver::start_program("/no/such/safaridriver") {
            Ok(_) => panic!("missing driver must fail"),
            Err(error) => error,
        };
        assert!(error.contains("Could not start safaridriver"));
    }

    #[cfg(unix)]
    #[test]
    fn startup_reports_early_exit() {
        let error = match SafariDriver::start_program("/usr/bin/false") {
            Ok(_) => panic!("exited driver must fail"),
            Err(error) => error,
        };
        assert!(error.contains("exited during startup"));
    }

    #[cfg(unix)]
    #[test]
    fn driver_session_lifecycle() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("letronna-webdriver-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let program = dir.join("driver");
        let deleted = dir.join("deleted");
        let script = format!(r##"#!/usr/bin/env python3
import http.server, json, sys
class Handler(http.server.BaseHTTPRequestHandler):
 def log_message(self, *args): pass
 def reply(self, value):
  data = json.dumps({{'value': value}}).encode()
  self.send_response(200); self.send_header('Content-Length', str(len(data))); self.end_headers(); self.wfile.write(data)
 def do_GET(self): self.reply({{'ready': True}})
 def do_POST(self):
  self.rfile.read(int(self.headers.get('Content-Length', 0)))
  self.reply({{'sessionId': 'test-session'}})
 def do_DELETE(self):
  open({marker:?}, 'w').write(self.path)
  self.reply(None)
http.server.HTTPServer(('127.0.0.1', int(sys.argv[2])), Handler).serve_forever()
"##, marker = deleted.to_string_lossy());
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
        let pid;
        {
            let mut driver = SafariDriver::start_program(program.to_str().unwrap()).unwrap();
            pid = driver.child.id();
            assert_eq!(driver.create_session().unwrap(), "test-session");
            assert!(driver.create_session().is_err());
        }
        assert_eq!(std::fs::read_to_string(&deleted).unwrap(), "/session/test-session");
        assert!(!std::process::Command::new("kill").args(["-0", &pid.to_string()]).status().unwrap().success());
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn server(response: &'static str) -> (u16, thread::JoinHandle<String>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let mut request = vec![0; 8192];
            let n = stream.read(&mut request).unwrap();
            stream.write_all(response.as_bytes()).unwrap();
            String::from_utf8_lossy(&request[..n]).into_owned()
        });
        (port, handle)
    }

    #[test]
    fn request_decodes_value_and_encodes_path_segments() {
        let (port, server) = server("HTTP/1.1 200 OK\r\nContent-Length: 24\r\nConnection: close\r\n\r\n{\"value\":{\"ready\":true}}");
        let transport = Transport::new(port, Duration::from_secs(2)).unwrap();
        assert_eq!(
            transport
                .request(Method::GET, &["session", "a/b?c"], None)
                .unwrap(),
            json!({"ready": true})
        );
        assert!(server
            .join()
            .unwrap()
            .starts_with("GET /session/a%2Fb%3Fc HTTP/1.1"));
    }

    #[test]
    fn protocol_errors_and_invalid_responses_are_reported() {
        let body = r#"{"value":{"error":"invalid session id","message":"gone"}}"#;
        let response: &'static str = Box::leak(
            format!(
                "HTTP/1.1 404 Not Found\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .into_boxed_str(),
        );
        let (port, first_server) = server(response);
        let transport = Transport::new(port, Duration::from_secs(2)).unwrap();
        let error = transport
            .request(Method::GET, &["status"], None)
            .unwrap_err();
        assert!(error.contains("invalid session id") && error.contains("gone"));
        first_server.join().unwrap();
        let (port, server) =
            server("HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}");
        assert!(Transport::new(port, Duration::from_secs(2))
            .unwrap()
            .request(Method::GET, &["status"], None)
            .unwrap_err()
            .contains("no value"));
        server.join().unwrap();
    }

    #[test]
    fn rejects_bad_paths_and_does_not_follow_redirects() {
        let (port, server) = server("HTTP/1.1 302 Found\r\nLocation: http://example.com/\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}");
        let transport = Transport::new(port, Duration::from_secs(2)).unwrap();
        assert!(transport.request(Method::GET, &[".."], None).is_err());
        assert!(transport.request(Method::GET, &["status"], None).is_err());
        server.join().unwrap();
    }
}
