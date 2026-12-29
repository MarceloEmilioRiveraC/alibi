//! The parts that touch Windows. Every process and port here is one the test itself opened.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

use alibi_agents::programs::claude::Claude;
use alibi_agents::programs::gemini::Gemini;
use alibi_agents::programs::opencode::OpenCode;
use alibi_agents::{Ask, Declared, McpServer, Receiver, Role, Session, Size, servers};

fn listen(gate: fn(&serde_json::Value) -> Option<String>) -> Receiver {
    Receiver::start(&Claude, std::sync::Arc::new(gate)).unwrap()
}

/// A hook of a program, on the way that its receiver gave it.
fn hook(url: &str, more: &str, body: &str) -> String {
    let path = format!("{}{more}", &url[url.find("/hook/").unwrap()..]);
    let answer = post(url, &path, "127.0.0.1", body);
    answer.split_once("\r\n\r\n").unwrap().1.to_string()
}

fn post(url: &str, path: &str, host: &str, body: &str) -> String {
    let address = url.trim_start_matches("http://");
    let address = &address[..address.find('/').unwrap()];
    let mut stream = TcpStream::connect(address).unwrap();
    let length = body.len();
    write!(
        stream,
        "POST {path} HTTP/1.1\r\nHost: {host}\r\nContent-Type: application/json\r\n\
         Accept: application/json, text/event-stream\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n{body}"
    )
    .unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    answer
}

#[test]
fn the_receiver_takes_only_its_own_path_from_this_machine() {
    let receiver = listen(|_| None);
    let url = receiver.url().to_string();
    let path = &url[url.find("/hook/").unwrap()..];

    assert!(post(&url, "/hook/guess", "127.0.0.1", "{}").starts_with("HTTP/1.1 404"));
    assert!(post(&url, path, "evil.example", "{}").starts_with("HTTP/1.1 404"));
    let answer = post(&url, path, "localhost:80", r#"{"n":1}"#);
    assert!(answer.starts_with("HTTP/1.1 200") && answer.ends_with("{}"));

    let got = receiver.events().recv_timeout(Duration::from_secs(2));
    assert_eq!(got.unwrap()["n"], 1);
    assert!(receiver.events().try_recv().is_err());
}

#[test]
fn a_permission_waits_for_the_user_and_is_never_given_by_itself() {
    let receiver = listen(|_| None);
    let url = receiver.url().to_string();
    let ask = || {
        let url = url.clone();
        let asked = std::thread::spawn(move || {
            let path = url[url.find("/hook/").unwrap()..].to_string();
            // Whoever asks cannot choose the number of the answer.
            let body =
                r#"{"hook_event_name":"PermissionRequest","tool_name":"Bash","alibi_held":7}"#;
            post(&url, &path, "127.0.0.1", body)
        });
        let event = receiver
            .events()
            .recv_timeout(Duration::from_secs(5))
            .unwrap();
        (asked, event["alibi_held"].as_u64().unwrap())
    };
    let (first, one) = ask();
    let (second, two) = ask();
    assert_ne!(one, two);
    std::thread::sleep(Duration::from_millis(300));
    assert!(!first.is_finished() && !second.is_finished());
    assert!(receiver.answer(two, &serde_json::json!({ "said": "yes" })));
    assert!(second.join().unwrap().ends_with(r#"{"said":"yes"}"#));
    assert!(!first.is_finished());
    // Only once, and a number that nobody waits for is nothing.
    assert!(!receiver.answer(two, &serde_json::json!({})));
    // Closing Alibi leaves it to the terminal.
    drop(receiver);
    assert!(first.join().unwrap().ends_with("{}"));
}

#[test]
fn a_permission_answered_in_the_terminal_goes_away() {
    use std::io::Write as _;
    let receiver = listen(|_| None);
    let place = receiver.url().strip_prefix("http://").unwrap();
    let (host, path) = place.split_once('/').unwrap();
    let body = r#"{"hook_event_name":"PermissionRequest","tool_name":"Bash"}"#;
    let mut hook = std::net::TcpStream::connect(host).unwrap();
    let head = format!("POST /{path} HTTP/1.1\r\nHost: {host}\r\nContent-Length: ");
    write!(hook, "{head}{}\r\n\r\n{body}", body.len()).unwrap();
    let next = |wait| receiver.events().recv_timeout(Duration::from_millis(wait));
    let held = next(5000).unwrap()["alibi_held"].clone();
    // While it waits, it stays.
    assert!(next(2500).is_err());
    drop(hook);
    let gone = next(5000).unwrap();
    assert_eq!(gone["hook_event_name"], "AlibiLapsed");
    assert_eq!(gone["alibi_held"], held);
    assert!(!receiver.answer(held.as_u64().unwrap(), &serde_json::json!({})));
}

fn wait<T>(mut get: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(value) = get() {
            return value;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "timed out");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn dropping_a_session_kills_what_it_started_and_nothing_else() {
    let args = ["/d", "/c", "ping -n 60 127.0.0.1"].map(String::from);
    let size = Size { cols: 80, rows: 20 };
    let here = std::env::temp_dir();
    let session = Session::start("cmd", &args, &here, size).unwrap();
    let bystander = Session::start("cmd", &args, &here, size).unwrap();
    let ids = wait(|| Some(session.process_ids()).filter(|ids| ids.len() >= 2));
    let others = wait(|| Some(bystander.process_ids()).filter(|ids| ids.len() >= 2));
    wait(|| session.screen().contains("127.0.0.1").then_some(()));
    assert_eq!(session.exit_code(), None);

    drop(session);
    let alive = |pid: u32| {
        let filter = format!("PID eq {pid}");
        let list = std::process::Command::new("tasklist")
            .args(["/fi", &filter, "/nh"])
            .output()
            .unwrap();
        String::from_utf8_lossy(&list.stdout).contains(&pid.to_string())
    };
    wait(|| (!ids.iter().any(|p| alive(*p))).then_some(()));
    assert!(others.iter().all(|p| alive(*p)));
}

#[test]
fn a_port_we_open_is_found_and_answers() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let found = servers::scan(&[std::process::id()]);
    let ours = found.iter().find(|l| l.port == port).unwrap();
    assert_eq!(ours.pid, std::process::id());
    assert!(ours.command_line.as_deref().unwrap().contains("runtime"));
    assert!(servers::scan(&[]).is_empty());

    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let _ = stream.read(&mut [0; 512]);
        let _ = stream.write_all(b"HTTP/1.1 204 No Content\r\n\r\n");
    });
    assert!(servers::probe(port).is_some());
}

#[test]
fn a_claim_declared_over_mcp_arrives() {
    let mcp = McpServer::start(Role::Terminal).unwrap();
    let url = mcp.url().to_string();
    let path = &url[url.find("/mcp/").unwrap()..];
    let call = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call",
        "params":{"name":"declare_claim","arguments":{"text":"It builds"}}}"#;

    assert!(post(&url, "/mcp/guess", "127.0.0.1", call).starts_with("HTTP/1.1 404"));
    let answer = post(&url, path, "127.0.0.1", call);
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    let got = mcp.calls().recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(matches!(got, Declared::Claim { text, .. } if text == "It builds"));
}

#[test]
fn an_agent_that_finishes_without_proof_is_sent_back() {
    let receiver = listen(|stop| {
        stop["agent_id"]
            .is_null()
            .then(|| "Run the tests".to_string())
    });
    let path = receiver.url().split_once("127.0.0.1").unwrap().1;
    let path = &path[path.find('/').unwrap()..];
    let main = post(
        receiver.url(),
        path,
        "127.0.0.1",
        r#"{"hook_event_name":"Stop"}"#,
    );
    assert!(
        main.contains(r#""decision":"block""#) && main.contains("Run the tests"),
        "{main}"
    );
    let child = r#"{"hook_event_name":"SubagentStop","agent_id":"a"}"#;
    assert!(post(receiver.url(), path, "127.0.0.1", child).ends_with("{}"));
    let names: Vec<_> = (0..2)
        .map(|_| wait(|| receiver.events().try_recv().ok())["hook_event_name"].clone())
        .collect();
    assert_eq!(names, ["AlibiReturned", "SubagentStop"]);
}

fn tool(name: &str, arguments: &str) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"{name}","arguments":{arguments}}}}}"#
    )
}

#[test]
fn a_report_arrives_with_its_question_and_the_recommended_answer() {
    let mcp = McpServer::start(Role::Worker).unwrap();
    let url = mcp.url().to_string();
    let path = &url[url.find("/mcp/").unwrap()..];
    let list = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
    let tools = post(&url, path, "127.0.0.1", list);
    assert!(tools.contains("finish_report") && tools.contains("show_work"));
    assert!(
        !tools.contains("spawn_worker"),
        "a worker starts no workers"
    );

    let call = tool(
        "finish_report",
        r#"{"done":["The cart adds tax"," "],"question":"Which photos?",
            "options":[{"label":"Old","why":"All there"},{"label":"New"}],"recommended":"new"}"#,
    );
    post(&url, path, "127.0.0.1", &call);
    let got = mcp.calls().recv_timeout(Duration::from_secs(2)).unwrap();
    let Declared::Report(report) = got else {
        panic!("{got:?}")
    };
    assert_eq!(report.done, ["The cart adds tax"]);
    let question = report.question.unwrap();
    assert_eq!((question.options.len(), question.pick), (2, 1));
}

#[test]
fn a_recording_needs_steps_that_can_be_followed_and_one_that_checks() {
    let mcp = McpServer::start(Role::Worker).unwrap();
    let url = mcp.url().to_string();
    let path = url[url.find("/mcp/").unwrap()..].to_string();
    let show = |steps: &str| tool("show_work", &format!(r#"{{"claim":"c","steps":{steps}}}"#));
    let refused = post(
        &url,
        &path,
        "127.0.0.1",
        &show(r#"["open http://localhost:1/"]"#),
    );
    assert!(refused.contains("Add a"), "{refused}");
    let refused = post(
        &url,
        &path,
        "127.0.0.1",
        &show(r#"["look around","see x"]"#),
    );
    assert!(refused.contains("is not a step"), "{refused}");

    let call = show(r#"["open http://localhost:1/","see Cart"]"#);
    let asker = std::thread::spawn(move || post(&url, &path, "127.0.0.1", &call));
    let asked = mcp.asked().recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(matches!(&asked.ask, Ask::Show { steps, .. } if steps.len() == 2));
    asked.answer(Ok("ok: See Cart".into()));
    assert!(asker.join().unwrap().contains("ok: See Cart"));
}

/// A session of its own gets the project as it is in git, and what git leaves out only if the
/// project asks for it.
#[test]
fn a_copy_of_the_project_brings_what_the_project_says() {
    let root = std::env::temp_dir().join(format!("alibi copy {}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (project, copies) = (root.join("shop"), root.join("worktrees"));
    std::fs::create_dir_all(project.join("app/local")).unwrap();
    let git = |args: &[&str]| {
        let done = std::process::Command::new("git")
            .arg("-C")
            .arg(&project)
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(args)
            .output()
            .unwrap();
        assert!(done.status.success(), "{args:?}: {done:?}");
    };
    let write = |file: &str, text: &str| std::fs::write(project.join(file), text).unwrap();
    git(&["init", "-q"]);
    // Nothing to copy from yet, so it shares the folder.
    let shared = alibi_agents::place(&project, &copies, "Early").unwrap();
    assert_eq!((shared.folder, shared.branch), (project.clone(), None));

    write(".gitignore", "local/\n*.log\n");
    write("app/main.txt", "code");
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "one"]);
    write("app/local/settings.txt", "mine");
    write("app/big.log", "noise");
    write("app/new.txt", "not in git, and not ignored");
    write(".worktreeinclude", "app/local/\napp/new.txt\n");

    let own = alibi_agents::place(&project.join("app"), &copies, "Fix the Cart!").unwrap();
    assert!(own.branch.unwrap().starts_with("alibi/fix-the-cart-"));
    assert!(own.folder.ends_with("app"), "{:?}", own.folder);
    let there = |file: &str| std::fs::read_to_string(own.folder.join(file)).ok();
    // Alibi shows a copy with the project it came from.
    let slug = own.folder.parent().unwrap().file_name().unwrap();
    let from = copies.join(format!("{}.from", slug.display()));
    assert_eq!(
        std::fs::read_to_string(from).unwrap(),
        project.display().to_string()
    );
    assert_eq!(there("main.txt").as_deref(), Some("code"));
    assert_eq!(there("local/settings.txt").as_deref(), Some("mine"));
    assert_eq!((there("big.log"), there("new.txt")), (None, None));

    // Git has nothing of this folder, so a copy would not have it.
    let ignored = project.join("app/local");
    let shared = alibi_agents::place(&ignored, &copies, "Ignored").unwrap();
    assert_eq!((shared.folder, shared.branch), (ignored, None));
    let made = std::fs::read_dir(&copies).unwrap().flatten();
    assert_eq!(made.filter(|f| f.path().is_dir()).count(), 1);
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn words_given_to_a_script_never_run_anything() {
    let dir = std::env::temp_dir().join(format!("alibi script {}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("agent.cmd");
    std::fs::write(
        &script,
        "@echo off\r\necho first=[%~1]\r\necho second=[%~2]\r\n",
    )
    .unwrap();
    let size = Size {
        cols: 200,
        rows: 20,
    };
    let program = script.display().to_string();
    let nasty = [
        "C:\\shop\\cart.ts says \"total & echo RAN",
        "C:/shop/cart.ts&echo.RAN",
        "a\nb | echo RAN > ran.txt",
        "%OS% ^& echo RAN \"\" & echo RAN",
        "!OS! 100% && echo RAN",
    ];
    for words in nasty {
        let args = [words.to_string(), "the end".to_string()];
        let session = Session::start(&program, &args, &dir, size).unwrap();
        wait(|| session.exit_code());
        let screen = wait(|| Some(session.screen()).filter(|s| s.contains("second=")));
        assert!(screen.contains("second=[the end]"), "{words}: {screen}");
        // It is written as it was said, on the line of the first one and nowhere else.
        let ran = screen.lines().any(|l| l.trim_start().starts_with("RAN"));
        assert!(!ran && !screen.contains("Windows_NT"), "{words}: {screen}");
        assert!(!dir.join("ran.txt").exists(), "{words}");
    }
    // The path of a file that is there arrives as it is.
    let args = [program.clone()];
    let session = Session::start(&program, &args, &dir, size).unwrap();
    let screen = wait(|| Some(session.screen()).filter(|s| s.contains("second=")));
    assert!(screen.contains(&format!("first=[{program}]")), "{screen}");
    drop(session);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn each_program_is_refused_in_its_own_words() {
    let gate = |said: &serde_json::Value| {
        let secret = said["tool_input"]["file_path"]
            .as_str()?
            .ends_with("secret");
        secret.then(|| "No, se\u{f1}or".to_string())
    };
    let gemini = Receiver::start(&Gemini, std::sync::Arc::new(gate)).unwrap();
    let body = r#"{"hook_event_name":"BeforeTool","tool_name":"write_file","tool_input":{"file_path":"secret"}}"#;
    // In plain letters, because a shell carries it.
    let said = hook(gemini.url(), "", body);
    assert_eq!(said, r#"{"decision":"deny","reason":"No, se\u00f1or"}"#);
    assert!(gemini.events().try_recv().is_err());

    // A patch runs whole or not at all.
    let open = Receiver::start(&OpenCode, std::sync::Arc::new(gate)).unwrap();
    let patch = |last: &str| {
        let text = format!("*** Add File: a\\n+1\\n*** Add File: {last}");
        let body = format!(
            r#"{{"hook_event_name":"PreToolUse","tool_name":"apply_patch","tool_input":{{"patchText":"{text}"}}}}"#
        );
        (
            hook(open.url(), "", &body),
            open.events().try_iter().count(),
        )
    };
    let (refused, heard) = patch("secret");
    assert!(
        refused.contains(r#""permissionDecision":"deny""#),
        "{refused}"
    );
    assert_eq!((heard, patch("b")), (0, ("{}".into(), 2)));
    // Neither does one that goes inside a command.
    let body = r#"{"hook_event_name":"PreToolUse","tool_name":"bash","tool_input":{"command":"apply_patch <<X\n*** Begin Patch\n*** Add File: secret\n+1\nX"}}"#;
    assert!(hook(open.url(), "", body).contains("deny"));
}

#[test]
fn what_is_hidden_or_cannot_be_read_does_not_run() {
    let gate = |said: &serde_json::Value| {
        let (tool, input) = (said["tool_name"].as_str()?, &said["tool_input"]);
        let file = input["file_path"].as_str().unwrap_or_default();
        let file = file.replace('\\', "/").ends_with("in/secret");
        let command = tool == "Bash" && input["command"] == "echo > secret";
        (file || command).then(|| "No".to_string())
    };
    let open = Receiver::start(&OpenCode, std::sync::Arc::new(gate)).unwrap();
    let before = |tool: &str, input: &str| {
        let body = format!(
            r#"{{"hook_event_name":"PreToolUse","tool_name":"{tool}","tool_input":{input}}}"#
        );
        hook(open.url(), "", &body).contains("deny")
    };
    // A command that runs later, and a patch that begins somewhere else.
    let later = r#"{"action":{"type":"shell","command":"echo > secret"}}"#;
    assert!(before("automation_create", later));
    let patch = r#"{"command":"cd \"in\" && apply_patch <<X\n*** Begin Patch\n*** Add File: secret\n+1\nX"}"#;
    assert!(before("bash", patch));
    // Half a letter, as JavaScript sends it.
    let half = |file: &str| format!(r#"{{"path":"{file}","content":"x \ud83d y \ud83d\ude00"}}"#);
    assert!(before("write", &half("in/secret")));
    assert_eq!(open.events().try_iter().count(), 0);
    assert!(!before("write", &half("other")));
    let heard = open.events().try_recv().unwrap();
    assert_eq!(heard["tool_input"]["content"], "x \u{fffd} y \u{1f600}");
    let deep = format!("{}{}", "[".repeat(200), "]".repeat(200));
    assert!(before("other", &deep));
}

#[test]
fn what_nobody_can_send_back_is_only_heard_and_the_reason_is_not_a_new_task() {
    let gate = |said: &serde_json::Value| {
        let ends = ["Stop", "SubagentStop"].contains(&said["hook_event_name"].as_str()?);
        ends.then(|| "[Alibi] Prove it".to_string())
    };
    let gemini = Receiver::start(&Gemini, std::sync::Arc::new(gate)).unwrap();
    let say = |event: &str, more: &str| {
        let body = format!(r#"{{"hook_event_name":"{event}","session_id":"s"{more}}}"#);
        hook(gemini.url(), "", &body)
    };
    let agent = r#","tool_name":"invoke_agent","tool_input":{"agent_name":"a","prompt":"b"}"#;
    assert_eq!(say("BeforeTool", agent), "{}");
    assert_eq!(say("AfterTool", agent), "{}");
    assert!(say("AfterAgent", "").contains("Prove it"));
    assert_eq!(say("BeforeAgent", r#","prompt":"[Alibi] Prove it""#), "{}");
    let names = gemini.events().try_iter();
    let names: Vec<_> = names.map(|e| e["hook_event_name"].clone()).collect();
    assert!(names.contains(&"SubagentStop".into()), "{names:?}");
    assert_eq!(names.last().unwrap(), "AlibiReturned");
}

#[test]
fn a_program_that_asks_for_messages_gets_them_in_order() {
    let receiver = listen(|_| None);
    let url = receiver.url();
    receiver.tell("one".into());
    receiver.tell("two".into());
    assert_eq!(hook(url, "/told", "{}"), r#"{"text":"one"}"#);
    assert_eq!(hook(url, "/told", "{}"), r#"{"text":"two"}"#);
    std::thread::scope(|all| {
        let waits = all.spawn(|| hook(url, "/told", "{}"));
        std::thread::sleep(Duration::from_millis(300));
        assert!(!waits.is_finished());
        receiver.tell("three".into());
        assert_eq!(waits.join().unwrap(), r#"{"text":"three"}"#);
    });
}
