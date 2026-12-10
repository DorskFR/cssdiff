use std::path::Path;

/// Serves `root` over HTTP until the test process exits: `/x` maps to
/// `x`, `x.html` or `x/index.html`; anything else is a 404.
pub fn serve(root: &Path) -> String {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let root = root.to_path_buf();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap() == 0 || header == "\r\n" {
                    break;
                }
            }
            let path = line
                .split(' ')
                .nth(1)
                .unwrap_or("/")
                .trim_start_matches('/');
            let found = [
                root.join(path),
                root.join(format!("{path}.html")),
                root.join(path).join("index.html"),
            ]
            .into_iter()
            .find(|p| p.is_file());
            let (status, body) = match found {
                Some(p) => ("200 OK", std::fs::read(p).unwrap()),
                None => ("404 Not Found", b"<!doctype html><p>missing</p>".to_vec()),
            };
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            )
            .unwrap();
            stream.write_all(&body).unwrap();
        }
    });
    format!("http://{addr}")
}
