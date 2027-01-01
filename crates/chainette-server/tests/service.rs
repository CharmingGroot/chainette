use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const EXAMPLES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples");
const WAIT: Duration = Duration::from_secs(60);

const RULES: &str = "
rules:
  - id: pair
    events: [{ as: a, kind: x }, { as: b, kind: y }]
    relate: [{ same: entity, of: [a, b] }]
    time: [{ from: a, to: b, max: 10m }]
    emit: { kind: z, entity: a }
";

struct Service {
    child: Child,
    address: String,
    lines: Receiver<String>,
}

struct Response {
    status: u16,
    headers: BTreeMap<String, String>,
    body: String,
}

impl Service {
    fn start(arguments: &[&str]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_chainette-server"))
            .args(["--listen", "127.0.0.1:0"])
            .args(arguments)
            .current_dir(EXAMPLES)
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stderr = BufReader::new(child.stderr.take().unwrap());
        let (sender, lines) = channel();
        thread::spawn(move || {
            for line in stderr.lines().map_while(Result::ok) {
                let _ = sender.send(line);
            }
        });
        let first: String = lines.recv_timeout(WAIT).unwrap();
        let address = first.strip_prefix("listening on http://").expect(&first);
        Self {
            address: address.to_owned(),
            child,
            lines,
        }
    }

    fn line(&self) -> String {
        self.lines.recv_timeout(WAIT).unwrap()
    }

    /// Sends the head of a request without its body.
    fn open(&self, method: &str, path: &str, headers: &str) -> TcpStream {
        let mut stream = TcpStream::connect(&self.address).unwrap();
        stream.set_read_timeout(Some(WAIT)).unwrap();
        let head =
            format!("{method} {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n{headers}\r\n");
        stream.write_all(head.as_bytes()).unwrap();
        stream
    }

    /// Sends the head of a request and waits until the service reads the body.
    fn open_evaluation(&self, length: usize) -> TcpStream {
        let headers = format!("Content-Length: {length}\r\nExpect: 100-continue\r\n");
        let mut stream = self.open("POST", "/v1/run/web", &headers);
        let mut interim = [0; 25];
        stream.read_exact(&mut interim).unwrap();
        assert_eq!(&interim, b"HTTP/1.1 100 Continue\r\n\r\n");
        stream
    }

    fn send(&self, method: &str, path: &str, body: &[u8]) -> Response {
        let length = format!("Content-Length: {}\r\n", body.len());
        let mut stream = self.open(method, path, &length);
        let _ = stream.write_all(body);
        response(stream)
    }

    fn post(&self, path: &str, body: impl AsRef<[u8]>) -> Response {
        self.send("POST", path, body.as_ref())
    }

    #[cfg(unix)]
    fn terminate(&self) {
        let id = self.child.id().to_string();
        assert!(
            Command::new("kill")
                .args(["-TERM", &id])
                .status()
                .unwrap()
                .success()
        );
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn response(mut stream: TcpStream) -> Response {
    let mut bytes = Vec::new();
    let _ = stream.read_to_end(&mut bytes);
    let text = String::from_utf8(bytes).unwrap();
    let (head, body) = text.split_once("\r\n\r\n").expect(&text);
    let mut lines = head.split("\r\n");
    let status = lines.next().unwrap().split(' ').nth(1).unwrap();
    let headers = lines.map(|line| {
        let (name, value) = line.split_once(": ").unwrap();
        (name.to_ascii_lowercase(), value.to_owned())
    });
    Response {
        status: status.parse().unwrap(),
        headers: headers.collect(),
        body: body.to_owned(),
    }
}

impl Response {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(String::as_str)
    }

    /// Returns the status and the errors.
    fn errors(&self) -> (u16, Value) {
        let mut body: Value = serde_json::from_str(&self.body).expect(&self.body);
        assert_eq!(self.header("content-type"), Some("application/json"));
        (self.status, body["errors"].take())
    }
}

/// Runs the `chainette` command of the same build.
fn command(arguments: &[&str]) -> Output {
    let path = Path::new(env!("CARGO_BIN_EXE_chainette-server"));
    let path = path.with_file_name(format!("chainette{}", std::env::consts::EXE_SUFFIX));
    assert!(path.is_file(), "`cargo build -p chainette-cli` is required");
    Command::new(path)
        .args(arguments)
        .current_dir(EXAMPLES)
        .output()
        .unwrap()
}

fn directory(name: &str) -> PathBuf {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    path
}

/// Writes the rules of a test and returns the option `--rules` for them.
fn rules(test: &str, text: &str) -> (PathBuf, String) {
    let path = directory(test).join("rules.yaml");
    fs::write(&path, text).unwrap();
    let option = format!("--rules=web={}", path.display());
    (path, option)
}

fn event(id: &str, minute: u8, kind: &str) -> String {
    format!(
        r#"{{"id": "{id}", "at": "2026-01-05T10:{minute:02}:00Z", "kind": "{kind}", "entity": "e"}}"#
    )
}

fn encoded(text: &str) -> String {
    text.bytes().map(|byte| format!("%{byte:02X}")).collect()
}

#[test]
fn responses_are_identical_to_the_output_of_the_command() {
    let mut options = Vec::new();
    let examples = ["factory", "jobs", "network", "orders", "servers"].map(|name| {
        let rules = if name == "factory" {
            "rules"
        } else {
            "rules.yaml"
        };
        let mut paths = vec![format!("{name}/{rules}")];
        if !["jobs", "orders"].contains(&name) {
            paths.push(format!("{name}/topology.yaml"));
        }
        for (option, path) in ["--rules", "--topology"].iter().zip(&paths) {
            options.push(format!("{option}={name}={path}"));
        }
        (name, paths)
    });
    options.push("--threads=3".to_owned());
    let options: Vec<&str> = options.iter().map(String::as_str).collect();
    let service = Service::start(&options);

    let mut explained = 0;
    for (name, paths) in &examples {
        let file = format!("{name}/events.jsonl");
        let events = fs::read(Path::new(EXAMPLES).join(&file)).unwrap();
        let options: Vec<String> = ["--rules", "--topology"]
            .iter()
            .zip(paths)
            .map(|(option, path)| format!("{option}={path}"))
            .collect();
        let of_command = |action: &str, others: &[&str], ids: &[&str]| {
            let mut arguments = vec![action, "--json"];
            arguments.extend(options.iter().map(String::as_str));
            arguments.extend(others);
            arguments.push(&file);
            arguments.extend(ids);
            let output = command(&arguments);
            assert!(output.status.success(), "{arguments:?}");
            String::from_utf8(output.stdout).unwrap()
        };
        let same = |path: &str, expected: String| {
            let response = service.post(path, &events);
            assert_eq!(
                (response.status, &response.body),
                (200, &expected),
                "{path}"
            );
            assert_eq!(response.header("chainette-skipped-rules"), Some("0"));
            assert_eq!(response.header("chainette-excluded-lines"), Some("0"));
        };
        let report = of_command("run", &[], &[]);
        same(&format!("/v1/run/{name}"), report.clone());
        let time = "2026-01-08T19:00:00+09:00";
        same(
            &format!(
                "/v1/run/{name}?as_of={}&max_comparisons=100000",
                encoded(time)
            ),
            of_command(
                "run",
                &["--as-of", time, "--max-comparisons=100000", "--threads=1"],
                &[],
            ),
        );

        let explain = format!("/v1/explain/{name}");
        let report: Value = serde_json::from_str(&report).unwrap();
        for created in report["created"].as_array().unwrap() {
            let id = created["event"]["id"].as_str().unwrap();
            let rule = created["rule"].as_str().unwrap();
            let of_result = of_command("explain", &["--result", id], &[]);
            same(&format!("{explain}?result={}", encoded(id)), of_result);
            let of_event = of_command("explain", &["--rule", rule], &[id]);
            same(
                &format!("{explain}?rule={rule}&event={}", encoded(id)),
                of_event,
            );
            explained += 1;
        }
        same(&explain, of_command("explain", &[], &[]));
        let silent = of_command("explain", &["--silent=x"], &[]);
        same(&format!("{explain}?silent=x"), silent);
    }
    assert!(explained > 3, "{explained}");
}

#[test]
fn errors_contain_their_position() {
    let (_, option) = rules("errors", RULES);
    let service = Service::start(&[&option]);
    let lines = [
        event("1", 0, "x"),
        r#"{"id": "2"}"#.to_owned(),
        event("3", 1, " "),
        event("4", 2, "y"),
        event("4", 3, "y"),
    ];
    let missing = json!({ "line": 2, "message": "column 11: missing field `at`" });
    let response = service.post("/v1/run/web", lines.join("\n"));
    assert_eq!(response.errors(), (400, json!([missing])));
    assert_eq!(response.header("chainette-skipped-rules"), None);
    assert!(response.header("chainette-rules-digest").is_some());

    let readable = [&lines[0], &lines[2], &lines[3], &lines[4]].map(String::as_str);
    let invalid = json!([
        { "line": 2, "message": "event `3` has an empty kind" },
        { "line": 3, "message": "different events have the id `4`" },
        { "line": 4, "message": "different events have the id `4`" },
    ]);
    for path in ["/v1/run/web", "/v1/explain/web"] {
        let response = service.post(path, readable.join("\n"));
        assert_eq!(response.errors(), (400, invalid.clone()), "{path}");
        let response = service.post(&format!("{path}?skip_invalid=true"), lines.join("\n"));
        assert_eq!(response.status, 200);
        assert_eq!(response.header("chainette-excluded-lines"), Some("4"));
    }

    let future = event("9", 0, "x").replace("2026", "2999");
    let message = "event `9` has the time 2999-01-05T10:00:00Z, which is in the future. Correct \
                   the event, or set `as_of` to the time up to which the events are complete";
    let response = service.post("/v1/run/web", format!("{}\n{future}", lines[0]));
    assert_eq!(
        response.errors(),
        (400, json!([{ "line": 2, "message": message }]))
    );

    let (_, errors) = service.post("/v1/run/web", "{}\n".repeat(130)).errors();
    let errors = errors.as_array().unwrap();
    assert_eq!(
        (errors.len(), &errors[100]),
        (101, &json!({ "message": "30 further errors" }))
    );
}

#[test]
fn invalid_requests_are_errors() {
    let (_, option) = rules("requests", RULES);
    let service = Service::start(&[&option]);
    for (method, path, status, message) in [
        ("POST", "/v1/run/other", 404, "rules `other` do not exist"),
        ("POST", "/v1/run/", 404, "rules `` do not exist"),
        ("POST", "/v1/run", 404, "the path does not exist"),
        ("POST", "/", 404, "the path does not exist"),
        ("GET", "/v1/run/web", 405, "the path accepts only POST"),
        ("GET", "/v1/check", 405, "the path accepts only POST"),
        ("GET", "/v1/diff", 405, "the path accepts only POST"),
        (
            "POST",
            "/v1/diff?a=b",
            400,
            "the path accepts no parameters",
        ),
        ("POST", "/healthz", 405, "the path accepts only GET"),
        (
            "POST",
            "/v1/check?a=b",
            400,
            "the path accepts no parameters",
        ),
        (
            "POST",
            "/v1/run/web?rule=pair",
            400,
            "unknown parameter `rule`",
        ),
        (
            "POST",
            "/v1/explain/web?result=a",
            404,
            "result `a` does not exist",
        ),
        (
            "POST",
            "/v1/explain/web?event=a",
            404,
            "event `a` does not exist",
        ),
        (
            "POST",
            "/v1/explain/web?rule=a",
            404,
            "rule `a` does not exist",
        ),
        (
            "POST",
            "/v1/explain/web?rule=pair&silent=a",
            400,
            "rule `pair` does not accept a cause without an event",
        ),
        (
            "POST",
            "/v1/run/web?max_comparisons=1000001",
            400,
            "`max_comparisons=1000001`: the limit of the service is 1000000",
        ),
    ] {
        let response = service.send(method, path, b"");
        assert_eq!(
            response.errors(),
            (status, json!([{ "message": message }])),
            "{path}"
        );
        let allowed = match status {
            405 => Some(if method == "GET" { "POST" } else { "GET" }),
            _ => None,
        };
        assert_eq!(response.header("allow"), allowed);
    }
    for path in ["/healthz", "/readyz"] {
        let response = service.send("GET", path, b"");
        assert_eq!((response.status, response.body.as_str()), (200, "ok\n"));
    }
}

#[test]
fn a_rule_file_can_be_checked() {
    let (_, option) = rules("check", RULES);
    let service = Service::start(&[&option]);
    let check = |text: &str| service.post("/v1/check", text).errors();
    assert_eq!(check(RULES), (200, json!([])));
    let without_outcome = RULES.replace("    emit: { kind: z, entity: a }\n", "");
    let expected = json!([{
        "line": 3,
        "rule": "pair",
        "message": "rule `pair`: neither `cause` nor `emit` is given",
    }]);
    assert_eq!(check(&without_outcome), (400, expected));
    let (status, errors) = check(&RULES.replace("of: [a, b]", "of: [a, c]"));
    assert_eq!(
        (status, &errors[0]["rule"], &errors[0]["line"]),
        (400, &json!("pair"), &json!(3))
    );
    let (status, errors) = check("rules:\n  - ids: a\n");
    assert_eq!(
        (status, &errors[0]["line"], errors[0].get("rule")),
        (400, &json!(2), None)
    );
    let response = service.post("/v1/check", b"\xff");
    assert_eq!(
        response.errors(),
        (400, json!([{ "message": "the text is not UTF-8" }]))
    );
}

#[test]
fn two_reports_can_be_compared() {
    let (path, option) = rules("diff", RULES);
    let service = Service::start(&[&option]);
    let report = |events: &[String]| {
        let response = service.post("/v1/run/web?as_of=2026-01-05T11:00:00Z", events.join("\n"));
        assert_eq!(response.status, 200);
        response.body
    };
    let events = [event("1", 0, "x"), event("2", 1, "y"), event("3", 2, "y")];
    let (previous, current) = (report(&events[..2]), report(&events[1..]));
    let body = |previous: &str, current: &str| {
        format!("{{\"previous\": {previous}, \"current\": {current}}}")
    };
    let response = service.post("/v1/diff", body(&previous, &current));
    assert_eq!(response.status, 200);
    let found: Value = serde_json::from_str(&response.body).unwrap();
    let removed = json!([{
        "id": "pair#1+2", "type": "missing_events", "events": ["1"], "reason": null,
    }]);
    assert_eq!(found["results"]["removed"], removed);

    let write = |name: &str, text: &str| {
        let path = path.with_file_name(name);
        fs::write(&path, text).unwrap();
        path.to_str().unwrap().to_owned()
    };
    let files = [
        write("diff-previous.json", &previous),
        write("diff-current.json", &current),
    ];
    let output = command(&["diff", "--json", &files[0], &files[1]]);
    assert_eq!(output.stdout, response.body.as_bytes());

    let error = |body: String| {
        let (status, errors) = service.post("/v1/diff", body).errors();
        assert_eq!(status, 400);
        errors[0]["message"].as_str().unwrap().to_owned()
    };
    assert_eq!(
        error(format!("{{\"previous\": {previous}}}"))
            .split(" at")
            .next(),
        Some("missing field `current`")
    );
    let unknown = format!("{{\"other\": 1, {}", &body(&previous, &current)[1..]);
    assert!(error(unknown).starts_with("unknown field `other`"));
    let late = "{\"as_of\": \"2026-01-05T12:00:00Z\"}";
    assert!(error(body(late, &current)).starts_with("`as_of` of the previous report"));
}

#[test]
fn a_changed_rule_set_is_used_only_if_it_is_valid() {
    let (path, option) = rules("reload", RULES);
    let (other, _) = rules("reload-other", RULES);
    let other_option = format!("--rules=other={}", other.display());
    let topology = other.with_file_name("topology.yaml");
    fs::write(&topology, "links: []\n").unwrap();
    let topology_option = format!("--topology=other={}", topology.display());
    let service = Service::start(&[&option, &other_option, &topology_option, "--reload=1"]);
    let events = [event("1", 0, "x"), event("2", 1, "y")].join("\n");
    let kind = |name: &str| {
        let response = service.post(&format!("/v1/run/{name}"), &events);
        let digest = response
            .header("chainette-rules-digest")
            .unwrap()
            .to_owned();
        let body: Value = serde_json::from_str(&response.body).unwrap();
        (
            body["created"][0]["event"]["kind"]
                .as_str()
                .unwrap()
                .to_owned(),
            digest,
        )
    };
    let digest = |texts: &[&str]| -> String {
        let bytes = Sha256::digest(texts.concat());
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    };
    let first = ("z".to_owned(), digest(&[RULES]));
    let of_other = ("z".to_owned(), digest(&[RULES, "links: []\n"]));
    assert_eq!(
        (kind("web"), kind("other")),
        (first.clone(), of_other.clone())
    );

    let replace = |text: &str| {
        let temporary = path.with_file_name("rules.tmp");
        fs::write(&temporary, text).unwrap();
        fs::rename(&temporary, &path).unwrap();
    };
    replace("rules: [");
    assert_eq!(service.line(), "rules `web` not replaced:");
    let error = service.line();
    assert!(
        error.starts_with(&format!("{}:", path.display())),
        "{error}"
    );
    assert_eq!(kind("web"), first);

    thread::sleep(Duration::from_millis(2500));
    assert!(
        service.lines.try_recv().is_err(),
        "an error is printed once"
    );
    let changed = RULES.replace("kind: z", "kind: new");
    replace(&changed);
    let expected = digest(&[&changed]);
    assert_eq!(service.line(), format!("rules `web` replaced: {expected}"));
    assert_eq!(kind("web"), ("new".to_owned(), expected));
    assert_eq!(kind("other"), of_other);

    fs::remove_file(&path).unwrap();
    assert_eq!(service.line(), "rules `web` not replaced:");
    assert_eq!(kind("web").0, "new");
}

#[test]
fn large_bodies_are_rejected() {
    let (_, option) = rules("body", RULES);
    let service = Service::start(&[&option, "--max-body-bytes=100"]);
    let message = json!([{ "message": "the request body is larger than 100 bytes" }]);
    assert_eq!(service.post("/v1/run/web", "\n".repeat(100)).status, 200);
    assert_eq!(
        service.post("/v1/run/web", "\n".repeat(101)).errors(),
        (413, message.clone())
    );
    assert_eq!(
        service.post("/v1/check", "\n".repeat(101)).errors(),
        (413, message.clone())
    );

    let headers = "Content-Length: 101\r\nExpect: 100-continue\r\n";
    let rejected = response(service.open("POST", "/v1/run/web", headers));
    assert_eq!(rejected.errors(), (413, message.clone()));

    let mut stream = service.open("POST", "/v1/run/web", "Transfer-Encoding: chunked\r\n");
    let chunk = format!("33\r\n{}\r\n", "\n".repeat(0x33));
    let _ = stream.write_all(format!("{chunk}{chunk}0\r\n\r\n").as_bytes());
    assert_eq!(response(stream).errors(), (413, message));
}

#[test]
fn a_skipped_rule_is_apparent_in_the_headers() {
    let (_, option) = rules("skipped", RULES);
    let service = Service::start(&[&option, "--max-comparisons=3"]);
    let events: Vec<String> = (0..20)
        .map(|i| event(&i.to_string(), i, if i % 2 == 0 { "x" } else { "y" }))
        .collect();
    let events = events.join("\n");
    for path in ["/v1/run/web", "/v1/explain/web"] {
        let response = service.post(path, &events);
        assert_eq!(response.status, 200);
        assert_eq!(
            response.header("chainette-skipped-rules"),
            Some("1"),
            "{path}"
        );
    }
}

#[test]
fn requests_beyond_the_limit_are_rejected() {
    let (_, option) = rules("busy", RULES);
    let service = Service::start(&[&option, "--max-requests=1", "--timeout=2"]);
    let start = Instant::now();
    let waiting = service.open_evaluation(5);
    let message = "the maximum number of simultaneous evaluations is reached";
    let rejected = service.post("/v1/run/web", "");
    assert_eq!(rejected.errors(), (503, json!([{ "message": message }])));
    assert_eq!(rejected.header("retry-after"), Some("1"));
    assert_eq!(service.send("GET", "/healthz", b"").status, 200);

    let message = "the request exceeds the time limit of 2 s";
    assert_eq!(
        response(waiting).errors(),
        (503, json!([{ "message": message }]))
    );
    assert!(start.elapsed() >= Duration::from_secs(2));
    assert_eq!(service.post("/v1/run/web", "").status, 200);
}

/// Returns rules and events that require several seconds.
fn slow() -> (&'static str, String) {
    let rules = "
rules:
  - id: slow
    events: [{ as: a, kind: x }, { as: b, kind: y }]
    relate: [{ different: entity, of: [a, b] }]
    time: [{ from: a, to: b, max: 10m }]
    emit: { kind: z, entity: a }
";
    let events: Vec<String> = (0..8_000)
        .map(|i| event(&i.to_string(), 0, if i % 2 == 0 { "x" } else { "y" }))
        .collect();
    (rules, events.join("\n"))
}

#[test]
fn an_evaluation_after_the_time_limit_still_counts() {
    let (text, events) = slow();
    let (_, option) = rules("slow", text);
    let limits = [
        "--max-requests=1",
        "--timeout=1",
        "--max-comparisons=100000000",
    ];
    let service = Service::start(&[&[option.as_str()], &limits[..]].concat());
    let start = Instant::now();
    let response = service.post("/v1/run/web", &events);
    let message = "the request exceeds the time limit of 1 s";
    assert_eq!(response.errors(), (503, json!([{ "message": message }])));
    let response = service.post("/v1/run/web", "");
    assert_eq!(
        (response.status, response.header("retry-after")),
        (503, Some("1"))
    );
    while service.post("/v1/run/web", "").status != 200 {
        assert!(start.elapsed() < WAIT);
        thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(unix)]
#[test]
fn an_active_request_is_completed_before_the_service_ends() {
    let (_, option) = rules("terminate", RULES);
    let mut service = Service::start(&[&option]);
    let mut stream = service.open_evaluation(1);
    service.terminate();
    let start = Instant::now();
    while TcpStream::connect(&service.address).is_ok() {
        assert!(start.elapsed() < Duration::from_secs(20));
        thread::sleep(Duration::from_millis(20));
    }
    stream.write_all(b"\n").unwrap();
    assert_eq!(response(stream).status, 200);
    assert!(service.child.wait().unwrap().success());
}

#[test]
fn a_service_with_an_error_does_not_start() {
    let (path, option) = rules("invalid", "rules: [{ id: a }]");
    let other = format!(
        "--rules=other={}/missing.yaml",
        path.parent().unwrap().display()
    );
    let start = |arguments: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_chainette-server"));
        let output = command.args(arguments).output().unwrap();
        let text = String::from_utf8(output.stderr).unwrap();
        (output.status.code().unwrap(), text)
    };
    let (code, errors) = start(&[&option, &other]);
    assert_eq!((code, errors.lines().count()), (1, 2), "{errors}");
    assert!(
        errors.contains(&format!("{}:1: missing key", path.display())),
        "{errors}"
    );

    let (_, option) = rules("address", RULES);
    let service = Service::start(&[&option]);
    let (code, error) = start(&[&option, "--listen", &service.address]);
    assert!(
        code == 1 && error.starts_with(&format!("{}: ", service.address)),
        "{error}"
    );

    let usage = "\n`chainette-server --help` lists the options\n";
    for (arguments, error) in [
        (&[][..], "`--rules` is missing"),
        (&["--rules"], "`--rules` requires a value"),
        (
            &["--rules=a.yaml"],
            "`--rules a.yaml`: expected a name and a path, such as web=rules.yaml",
        ),
        (
            &["--rules=a="],
            "`--rules a=`: expected a name and a path, such as web=rules.yaml",
        ),
        (
            &["--rules=a/b=c"],
            "`--rules a/b=c`: the name can contain letters, digits, `-`, `_` and `.`",
        ),
        (
            &["--rules=..=c"],
            "`--rules ..=c`: the name can contain letters, digits, `-`, `_` and `.`",
        ),
        (
            &["--rules=a=b", "--rules=a=c"],
            "`--rules a` is given twice",
        ),
        (
            &["--rules=a=b", "--topology=b=c"],
            "`--topology b`: `--rules b` is missing",
        ),
        (
            &["--rules=a=b", "--settings=b=c"],
            "`--settings b`: `--rules b` is missing",
        ),
        (
            &["--rules=a=b", "--threads=0"],
            "`--threads 0`: expected a whole number greater than 0",
        ),
        (
            &["--rules=a=b", "--timeout=0"],
            "`--timeout 0`: expected a whole number greater than 0",
        ),
        (
            &["--rules=a=b", "--timeout=1", "--timeout=2"],
            "`--timeout` is given twice",
        ),
        (
            &["--rules=a=b", "--max-requests=1025"],
            "`--max-requests` is larger than 1024",
        ),
        (
            &["--rules=a=b", "--listen=8096"],
            "`--listen 8096`: expected an IP address with a port, such as 127.0.0.1:8096",
        ),
        (&["--color"], "unknown option `--color`"),
        (&["a.yaml"], "unexpected argument `a.yaml`"),
    ] {
        assert_eq!(start(arguments), (2, format!("error: {error}{usage}")));
    }
}

#[test]
fn a_client_that_closes_the_connection_does_not_block_the_service() {
    let (_, option) = rules("closed", RULES);
    let service = Service::start(&[&option, "--max-requests=1"]);
    for _ in 0..20 {
        let stream = service.open("POST", "/v1/run/web", "Content-Length: 5\r\n");
        stream.shutdown(Shutdown::Both).unwrap();
    }
    let start = Instant::now();
    while service.post("/v1/run/web", "").status != 200 {
        assert!(start.elapsed() < Duration::from_secs(20));
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn one_rule_file_can_have_different_settings() {
    let text = format!("settings: {{ limit: 5m }}\n{RULES}").replacen("10m", "$limit", 1);
    assert!(text.contains("$limit"), "{text}");
    let (path, north) = rules("settings", &text);
    let south = north.replacen("web=", "south=", 1);
    let settings = path.with_file_name("settings-south.txt");
    fs::write(&settings, "limit: 7m\n").unwrap();
    let option = format!("--settings=south={}", settings.display());
    let service = Service::start(&[&north, &south, &option, "--reload=1"]);
    let events = [event("1", 0, "x"), event("2", 6, "y")].join("\n");
    let run = |name: &str| {
        let response = service.post(&format!("/v1/run/{name}"), &events);
        let digest = response
            .header("chainette-rules-digest")
            .unwrap()
            .to_owned();
        let body: Value = serde_json::from_str(&response.body).unwrap();
        let results = body["created"].as_array().unwrap().len();
        (results, body["settings"]["limit"].clone(), digest)
    };
    let digest = |texts: &[&str]| -> String {
        let bytes = Sha256::digest(texts.concat());
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    };
    let first = (0, json!("5m"), digest(&[&text]));
    assert_eq!(run("web"), first);
    assert_eq!(
        run("south"),
        (1, json!("7m"), digest(&[&text, "limit: 7m\n"]))
    );

    fs::write(&settings, "limit: 4m\n").unwrap();
    let expected = digest(&[&text, "limit: 4m\n"]);
    assert_eq!(
        service.line(),
        format!("rules `south` replaced: {expected}")
    );
    assert_eq!(run("south"), (0, json!("4m"), expected));
    assert_eq!(run("web"), first);
}
