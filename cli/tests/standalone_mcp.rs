use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT: AtomicU64 = AtomicU64::new(1);

struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(".test-tmp")
            .join(format!(
                "standalone-mcp-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn cli(args: &[&str]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_reliquary"))
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "command {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

struct Mcp {
    child: Child,
    input: Option<ChildStdin>,
    output: BufReader<ChildStdout>,
    next_id: u64,
}

impl Mcp {
    fn start(rel: &str, phy: &str) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_reliquary"))
            .args(["mcp", "--rel", rel, "--phy", phy])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        Self {
            input: child.stdin.take(),
            output: BufReader::new(child.stdout.take().unwrap()),
            child,
            next_id: 1,
        }
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let request = json!({"jsonrpc":"2.0", "id":id, "method":method, "params":params});
        writeln!(self.input.as_mut().unwrap(), "{request}").unwrap();
        self.input.as_mut().unwrap().flush().unwrap();
        loop {
            let mut line = String::new();
            let count = self.output.read_line(&mut line).unwrap();
            assert_ne!(count, 0, "stdio MCP exited before replying to {method}");
            let response: Value = serde_json::from_str(&line)
                .unwrap_or_else(|error| panic!("stdio MCP emitted invalid JSON {line:?}: {error}"));
            if response.get("id") == Some(&json!(id)) {
                assert!(
                    response.get("error").is_none(),
                    "MCP protocol error: {response}"
                );
                return response["result"].clone();
            }
        }
    }

    fn initialize(&mut self) {
        let response = self.request(
            "initialize",
            json!({
                "protocolVersion":"2025-03-26",
                "capabilities":{},
                "clientInfo":{"name":"reliquary-standalone-mcp-test","version":"1"}
            }),
        );
        assert_eq!(response["serverInfo"]["name"], "reliquary");
        writeln!(
            self.input.as_mut().unwrap(),
            "{}",
            json!({"jsonrpc":"2.0", "method":"notifications/initialized"})
        )
        .unwrap();
        self.input.as_mut().unwrap().flush().unwrap();
    }

    fn tools(&mut self) -> Value {
        self.request("tools/list", json!({}))
    }

    fn call(&mut self, name: &str, arguments: Value) -> Value {
        self.request("tools/call", json!({"name":name, "arguments":arguments}))
    }

    fn finish(mut self) {
        drop(self.input.take());
        let status = self.child.wait().unwrap();
        assert!(status.success(), "MCP process exited with {status}");
    }
}

impl Drop for Mcp {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

fn contains_string(value: &Value, expected: &str) -> bool {
    match value {
        Value::String(value) => value.contains(expected),
        Value::Array(values) => values.iter().any(|value| contains_string(value, expected)),
        Value::Object(values) => values
            .values()
            .any(|value| contains_string(value, expected)),
        _ => false,
    }
}

fn structured(result: &Value) -> &Value {
    result
        .get("structuredContent")
        .or_else(|| result.get("structured_content"))
        .unwrap_or(result)
}

#[test]
fn plain_stdio_mcp_supports_exact_reads_owner_scope_durable_saves_and_pin_revisions() {
    let temp = Temp::new();
    let primary = temp.path("primary.rel");
    let phy = temp.path("private.phy");
    let foreign = temp.path("foreign.rel");
    let primary_path = primary.to_str().unwrap();
    let phy_path = phy.to_str().unwrap();
    let foreign_path = foreign.to_str().unwrap();

    cli(&["rel", "create", primary_path]);
    let private_owner = cli(&["phy", "create", phy_path])["owner"]["owner_id"].clone();
    cli(&["rel", "create", foreign_path]);
    let primary_owner = cli(&["rel", "info", primary_path])["owner"]["owner_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let foreign_owner = cli(&["rel", "info", foreign_path])["owner"]["owner_id"]
        .as_str()
        .unwrap()
        .to_owned();

    let external_text = "Exact known Memory from the existing CLI";
    let external = cli(&[
        "rel",
        "memory",
        "add",
        primary_path,
        "--title",
        "Known source",
        "--content",
        external_text,
        "--category",
        "test",
        "--type",
        "fact",
    ]);
    let foreign_memory = cli(&[
        "rel",
        "memory",
        "add",
        foreign_path,
        "--title",
        "Foreign source",
        "--content",
        "Must stay outside the admitted owner",
        "--category",
        "test",
        "--type",
        "fact",
    ]);
    let external_reference = json!({
        "kind":"memory",
        "owner_id":primary_owner,
        "memory_id":external["memory"]["id"],
        "revision":1
    });
    let foreign_reference = json!({
        "kind":"memory",
        "owner_id":foreign_owner,
        "memory_id":foreign_memory["memory"]["id"],
        "revision":1
    });

    let mut server = Mcp::start(primary_path, phy_path);
    server.initialize();
    let tool_list = server.tools();
    let names = tool_list["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect::<Vec<_>>();
    for name in [
        "memory_context_retrieval",
        "memory_read",
        "create_memory",
        "lookup_anchors",
        "pin_anchor",
        "modify_anchor",
    ] {
        assert!(names.contains(&name), "missing MCP tool {name}: {names:?}");
    }

    // A known exact Memory locator works before this connection asks for Context.
    let exact = server.call("memory_read", json!({"reference":external_reference}));
    assert!(!exact["isError"].as_bool().unwrap_or(false), "{exact}");
    assert!(
        contains_string(structured(&exact), external_text),
        "{exact}"
    );

    // A locator from an owner that was not mounted is not an authorization grant.
    let denied = server.call("memory_read", json!({"reference":foreign_reference}));
    assert!(
        denied["isError"].as_bool().unwrap_or(false) || structured(&denied).get("error").is_some(),
        "foreign owner reference was not denied: {denied}"
    );

    let save = json!({
        "scope":"rel",
        "request_id":"mcp-durable-save-1",
        "title":"User-origin saved fact",
        "content":"The fixture saves this through standalone MCP.",
        "category":"test",
        "type":"fact"
    });
    let saved = server.call("create_memory", save.clone());
    assert!(!saved["isError"].as_bool().unwrap_or(false), "{saved}");
    assert!(structured(&saved).is_object(), "{saved}");
    assert_eq!(structured(&saved)["created"], true);
    assert_eq!(
        structured(&saved)["memory"]["content"],
        "The fixture saves this through standalone MCP."
    );

    let private_save = json!({
        "scope": "phy",
        "request_id": "mcp-private-save-1",
        "title": "Private saved fact",
        "content": "The fixture saves this only in the active PHY.",
        "category": "fact",
        "type": "note",
    });
    let private_saved = server.call("create_memory", private_save.clone());
    assert_eq!(
        structured(&private_saved)["created"],
        true,
        "{private_saved}"
    );
    let private_reference = json!({"reference": {
        "kind": "memory",
        "owner_id": private_owner,
        "memory_id": structured(&private_saved)["memory"]["id"],
        "revision": structured(&private_saved)["memory"]["revision"],
    }});
    let exact = server.call("memory_read", private_reference.clone());
    assert!(
        contains_string(
            structured(&exact),
            "The fixture saves this only in the active PHY."
        ),
        "{exact}"
    );

    let pin = server.call(
        "pin_anchor",
        json!({"scope":"phy", "text":"Use the private PHY pin", "priority":"normal"}),
    );
    assert!(!pin["isError"].as_bool().unwrap_or(false), "{pin}");
    let pin = structured(&pin);
    let pin_id = pin["id"].as_str().unwrap();
    assert_eq!(pin_id.len(), 32);
    let revision = pin["revision"].as_u64().unwrap();
    assert_eq!(revision, 1);
    let pins = server.call(
        "lookup_anchors",
        json!({"scope":"phy", "query":"private PHY"}),
    );
    assert!(
        contains_string(structured(&pins), "Use the private PHY pin"),
        "{pins}"
    );
    let edited = server.call(
        "modify_anchor",
        json!({
            "scope":"phy",
            "id":pin_id,
            "revision":revision,
            "text":"Use the updated private PHY pin"
        }),
    );
    assert!(!edited["isError"].as_bool().unwrap_or(false), "{edited}");
    assert_eq!(structured(&edited)["revision"], 2);
    let pins = server.call("lookup_anchors", json!({"scope":"phy", "query":"updated"}));
    assert!(
        contains_string(structured(&pins), "Use the updated private PHY pin"),
        "{pins}"
    );
    assert_eq!(structured(&pins)["pins"][0]["revision"], 2);
    server.finish();

    let listed = cli(&["rel", "memory", "list", primary_path, "--limit", "128"]);
    assert!(
        contains_string(&listed, "The fixture saves this through standalone MCP."),
        "MCP save was not durable in the REL: {listed}"
    );

    let mut restarted = Mcp::start(primary_path, phy_path);
    restarted.initialize();
    let replay = restarted.call("create_memory", save);
    assert_eq!(
        structured(&replay)["memory"],
        structured(&saved)["memory"],
        "the same request ID must replay the original Memory after MCP restart"
    );
    assert_eq!(structured(&replay)["cut"], structured(&saved)["cut"]);
    assert_eq!(structured(&replay)["created"], false);
    let replay = restarted.call("create_memory", private_save);
    assert_eq!(
        structured(&replay)["memory"],
        structured(&private_saved)["memory"]
    );
    assert_eq!(structured(&replay)["created"], false);
    let private_exact = restarted.call("memory_read", private_reference);
    assert!(
        !private_exact["isError"].as_bool().unwrap_or(false),
        "{private_exact}"
    );
    restarted.finish();

    // Read-only MCP must hide write tools from tools/list.
    let mut ro_child = Command::new(env!("CARGO_BIN_EXE_reliquary"))
        .args(["mcp", "--rel", primary_path, "--read-only"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut ro = Mcp {
        input: ro_child.stdin.take(),
        output: BufReader::new(ro_child.stdout.take().unwrap()),
        child: ro_child,
        next_id: 1,
    };
    ro.initialize();
    let ro_tools: Vec<String> = ro.tools()["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap().to_owned())
        .collect();
    assert!(ro_tools.contains(&"memory_context_retrieval".to_owned()));
    assert!(ro_tools.contains(&"lookup_anchors".to_owned()));
    for write_tool in [
        "create_memory",
        "pin_anchor",
        "modify_anchor",
        "delete_anchor",
    ] {
        assert!(
            !ro_tools.contains(&write_tool.to_owned()),
            "read-only MCP unexpectedly advertised {write_tool}"
        );
    }
    ro.finish();
}
