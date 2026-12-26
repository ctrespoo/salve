//! Repassador HTTP entre o núcleo e o provedor, com falhas sob comando: corte, atraso e resposta
//! forjada por pedido. O servidor não para, porque outros testes podem estar usando.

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
    /// Trecho procurado no pedido inteiro: método, caminho e corpo.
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
    /// Escuta em uma porta própria com o mesmo número de dígitos da do provedor.
    pub fn start(target: String) -> Self {
        Self::listen(target, "127.0.0.1:0")
    }

    pub fn listen(target: String, local: &str) -> Self {
        let listener = TcpListener::bind(local).expect("porta livre");
        let address = format!("localhost:{}", listener.local_addr().expect("endereço").port());
        assert_eq!(target.len(), address.len(), "use SALVE_E2E=localhost:18008");
        let rules = Arc::<Mutex<Rules>>::default();
        let (shared, public) = (Arc::clone(&rules), address.clone());
        std::thread::spawn(move || {
            for client in listener.incoming().flatten() {
                let (rules, target, public) = (Arc::clone(&shared), target.clone(), public.clone());
                std::thread::spawn(move || serve(client, &rules, &target, &public));
            }
        });
        Self { address, rules }
    }

    pub fn cut(&self, cut: bool) {
        self.rules.lock().expect("trava").cut = cut;
    }

    pub fn delay(&self, matches: &'static str, delay: Duration) {
        self.push(Fault { matches, delay, status: None });
    }

    pub fn fail(&self, matches: &'static str, status: u16) {
        self.push(Fault { matches, delay: Duration::ZERO, status: Some(status) });
    }

    pub fn clear(&self) {
        self.rules.lock().expect("trava").faults.clear();
    }

    /// Demora e depois recusa: dá para ver o estado pendente antes da resposta.
    pub fn fail_after(&self, matches: &'static str, status: u16, delay: Duration) {
        self.push(Fault { matches, delay, status: Some(status) });
    }

    fn push(&self, fault: Fault) {
        self.rules.lock().expect("trava").faults.push(fault);
    }
}

/// Lê um pedido ou uma resposta: cabeçalho e o corpo anunciado.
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

/// Uma conexão por pedido: a resposta fecha, para as regras valerem no próximo.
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

fn serve(mut client: TcpStream, rules: &Mutex<Rules>, target: &str, public: &str) {
    let Some(request) = read_message(&mut client) else { return };
    let text = String::from_utf8_lossy(&request).into_owned();
    let (cut, fault) = {
        let rules = rules.lock().expect("trava");
        (rules.cut, rules.faults.iter().find(|fault| text.contains(fault.matches)).cloned())
    };
    if cut {
        return;
    }
    // O `.well-known` do provedor apontaria para o endereço real, contornando o repassador.
    if text.starts_with("GET /.well-known/") {
        return reply(&mut client, 404);
    }
    if let Some(fault) = &fault {
        std::thread::sleep(fault.delay);
        if let Some(status) = fault.status {
            return reply(&mut client, status);
        }
    }
    let Ok(mut server) = TcpStream::connect(target) else { return };
    if server.write_all(&closing(&request)).is_err() {
        return;
    }
    let Some(mut response) = read_message(&mut server) else { return };
    // O login anuncia o endereço público do servidor; a porta tem o mesmo tamanho.
    while let Some(at) = response.windows(target.len()).position(|w| w == target.as_bytes()) {
        response[at..at + public.len()].copy_from_slice(public.as_bytes());
    }
    if rules.lock().expect("trava").cut {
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
        "HTTP/1.1 {status} Teste\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
}
