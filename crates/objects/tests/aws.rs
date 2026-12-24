//! A store reached as the `AWS_*` variables say. Its own test binary with one test, since it sets
//! this process's variables.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;

use integra_objects::open;

/// The request a server standing in for MinIO was sent: its lines, up to the blank one.
fn asked(listener: &TcpListener) -> Vec<String> {
    let (stream, _) = listener.accept().unwrap();
    let mut reader = BufReader::new(stream);
    let mut lines = Vec::new();
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        if line.trim().is_empty() {
            break;
        }
        lines.push(line.trim().to_string());
    }
    let header = |name: &str| lines.iter().find_map(|l| l.to_ascii_lowercase().strip_prefix(name).map(str::to_string));
    let length = header("content-length:").map_or(0, |n| n.trim().parse().unwrap());
    reader.read_exact(&mut vec![0; length]).unwrap();
    let answer = "HTTP/1.1 200 OK\r\nETag: \"one\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
    reader.into_inner().write_all(answer.as_bytes()).unwrap();
    lines
}

#[test]
fn a_bucket_is_asked_where_and_as_whom_the_aws_variables_say() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let here = format!("http://{}", listener.local_addr().unwrap());
    let variables = [
        ("AWS_ACCESS_KEY_ID", "someone"),
        ("AWS_SECRET_ACCESS_KEY", "a secret"),
        ("AWS_DEFAULT_REGION", "auto"),
        ("AWS_ENDPOINT_URL", &here),
        ("AWS_ALLOW_HTTP", "true"),
        // Set to nothing, as a compose file passes on what it was not given: not set.
        ("AWS_SESSION_TOKEN", ""),
    ];
    for (name, value) in variables {
        // Safety: the only test of this binary, before anything else runs.
        unsafe { std::env::set_var(name, value) };
    }
    let worlds = open("s3://bucket/under/a/prefix").unwrap();
    let server = std::thread::spawn(move || asked(&listener));
    worlds.put("realm/manifest", b"one").unwrap();
    let request = server.join().unwrap();
    assert_eq!(request[0], "PUT /bucket/under/a/prefix/realm/manifest HTTP/1.1");
    let signed =
        request.iter().find(|l| l.to_ascii_lowercase().starts_with("authorization:")).expect("a signed request");
    assert!(signed.contains("Credential=someone/") && signed.contains("/auto/s3/aws4_request"), "{signed}");
    assert!(!request.iter().any(|l| l.to_ascii_lowercase().starts_with("x-amz-security-token")), "{request:?}");
}
