//! 시험용 HTTP 서버: 요청을 차례로 받아 정해 둔 답을 주고, 받은 요청(줄, 머리, 본문)을 돌려준다

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::thread;

use serde_json::Value;

#[derive(Debug, Clone)]
pub struct Got {
    /// "POST /v1/responses"
    pub line: String,
    /// 머리, 이름은 소문자
    pub headers: Vec<(String, String)>,
    pub body: Value,
}

impl Got {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
}

/// 답: (상태, 머리 덧붙임, 본문)
pub fn serve(replies: Vec<(u16, String, String)>) -> (String, thread::JoinHandle<Vec<Got>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let h = thread::spawn(move || {
        replies
            .into_iter()
            .map(|(status, extra, reply)| {
                let (stream, _) = listener.accept().unwrap();
                let mut r = BufReader::new(stream);
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                let mut headers = Vec::new();
                let mut len = 0usize;
                loop {
                    let mut h = String::new();
                    r.read_line(&mut h).unwrap();
                    if h == "\r\n" || h.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = h.split_once(':') {
                        let k = k.trim().to_ascii_lowercase();
                        let v = v.trim().to_string();
                        if k == "content-length" {
                            len = v.parse().unwrap_or(0);
                        }
                        headers.push((k, v));
                    }
                }
                let mut buf = vec![0; len];
                r.read_exact(&mut buf).unwrap();
                let resp = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n{reply}",
                    reply.len()
                );
                r.get_mut().write_all(resp.as_bytes()).unwrap();
                Got {
                    line: line.trim().trim_end_matches(" HTTP/1.1").to_string(),
                    headers,
                    body: serde_json::from_slice(&buf).unwrap_or(Value::Null),
                }
            })
            .collect()
    });
    (url, h)
}
