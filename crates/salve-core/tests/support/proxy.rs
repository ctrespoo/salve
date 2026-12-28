//! HTTP proxy for controlled interruptions, delays and synthetic responses. Other tests can keep using the
//! shared server.

use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Default)]
struct Rules {
    cut: bool,
    faults: Vec<Fault>,
}

#[derive(Clone)]
struct Fault {
    /// Match a substring against the full request, including method, path and body.
    matches: &'static str,
    delay: Duration,
    status: Option<u16>,
}

#[derive(Clone)]
pub struct Proxy {
    pub address: String,
    rules: Arc<Mutex<Rules>>,
}

impl Proxy {
    /// Listen on a dedicated port with as many digits as the provider’s port.
    pub fn start(target: String) -> Self {
        Self::listen(target, "127.0.0.1:0")
    }

    pub fn listen(target: String, local: &str) -> Self {
        let listener = TcpListener::bind(local).expect("available port");
        let address = format!("localhost:{}", listener.local_addr().expect("address").port());
        assert_eq!(target.len(), address.len(), "use SALVE_E2E=localhost:18008");
        // Synapse listens on IPv4. On Windows a failed IPv6 connection to
        // localhost can add two seconds to every proxied request. Preserve
        // the advertised Matrix name in the headers and response body.
        let endpoint = target
            .strip_prefix("localhost:")
            .map_or_else(|| target.clone(), |port| format!("127.0.0.1:{port}"));
        let rules = Arc::<Mutex<Rules>>::default();
        let (shared, public) = (Arc::clone(&rules), address.clone());
        std::thread::spawn(move || {
            for client in listener.incoming().flatten() {
                let (rules, target, public) = (Arc::clone(&shared), target.clone(), public.clone());
                let endpoint = endpoint.clone();
                std::thread::spawn(move || serve(client, &rules, &endpoint, &target, &public));
            }
        });
        Self { address, rules }
    }

    pub fn cut(&self, cut: bool) {
        self.rules.lock().expect("lock").cut = cut;
    }

    pub fn delay(&self, matches: &'static str, delay: Duration) {
        self.push(Fault { matches, delay, status: None });
    }

    pub fn fail(&self, matches: &'static str, status: u16) {
        self.push(Fault { matches, delay: Duration::ZERO, status: Some(status) });
    }

    pub fn clear(&self) {
        self.rules.lock().expect("lock").faults.clear();
    }

    /// Delay the rejection long enough to inspect the pending state.
    pub fn fail_after(&self, matches: &'static str, status: u16, delay: Duration) {
        self.push(Fault { matches, delay, status: Some(status) });
    }

    fn push(&self, fault: Fault) {
        self.rules.lock().expect("lock").faults.push(fault);
    }
}

/// Read the headers and declared body of one request or response.
fn read_message(stream: &mut TcpStream) -> Option<Vec<u8>> {
    let mut data = Vec::new();
    let mut buffer = [0; 16 * 1024];
    loop {
        if let Some(head) = data.windows(4).position(|window| window == b"\r\n\r\n") {
            let headers = String::from_utf8_lossy(&data[..head]).to_ascii_lowercase();
            let length = headers
                .lines()
                .find_map(|line| line.strip_prefix("content-length:")?.trim().parse::<usize>().ok());
            if data.len() >= head + 4 + length.unwrap_or(0) {
                return Some(data);
            }
        }
        match stream.read(&mut buffer) {
            Ok(0) | Err(_) => return None,
            Ok(read) => data.extend_from_slice(&buffer[..read]),
        }
    }
}

/// Close each connection after the response so new rules apply to the next request.
fn closing(message: &[u8]) -> Vec<u8> {
    let head = message.windows(4).position(|window| window == b"\r\n\r\n").unwrap_or(0);
    let headers = String::from_utf8_lossy(&message[..head]);
    let mut kept: Vec<&str> =
        headers.lines().filter(|line| !line.to_ascii_lowercase().starts_with("connection:")).collect();
    kept.push("Connection: close");
    let mut result = kept.join("\r\n").into_bytes();
    result.extend_from_slice(&message[head..]);
    result
}

fn serve(mut client: TcpStream, rules: &Mutex<Rules>, endpoint: &str, target: &str, public: &str) {
    let Some(request) = read_message(&mut client) else { return };
    let text = String::from_utf8_lossy(&request).into_owned();
    let (cut, fault) = {
        let rules = rules.lock().expect("lock");
        (rules.cut, rules.faults.iter().find(|fault| text.contains(fault.matches)).cloned())
    };
    if cut {
        return;
    }
    // The provider’s `.well-known` would point clients to the real address and bypass the proxy.
    if text.starts_with("GET /.well-known/") {
        return reply(&mut client, 404);
    }
    if let Some(fault) = &fault {
        std::thread::sleep(fault.delay);
        if let Some(status) = fault.status {
            return reply(&mut client, status);
        }
    }
    let Ok(mut server) = TcpStream::connect(endpoint) else { return };
    if server.write_all(&closing(&request)).is_err() {
        return;
    }
    let Some(mut response) = read_message(&mut server) else { return };
    // Login returns the public address. Both port strings have the same length.
    while let Some(at) = response.windows(target.len()).position(|w| w == target.as_bytes()) {
        response[at..at + public.len()].copy_from_slice(public.as_bytes());
    }
    if rules.lock().expect("lock").cut {
        return;
    }
    let _ = client.write_all(&closing(&response));
}

fn reply(client: &mut TcpStream, status: u16) {
    let code = match status {
        403 => "M_FORBIDDEN",
        404 => "M_NOT_FOUND",
        _ => "M_UNKNOWN",
    };
    let body = format!(r#"{{"errcode":"{code}","error":"falha do teste"}}"#);
    let _ = write!(
        client,
        "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}
