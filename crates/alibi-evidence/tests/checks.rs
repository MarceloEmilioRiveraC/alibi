use std::path::Path;

use alibi_evidence::*;

#[test]
fn check_of_knows_checks_and_whether_their_exit_code_counts() {
    const T: &str = "Tests pass";
    const B: &str = "Build succeeds";
    const Y: &str = "Types check";
    const L: &str = "Lint is clean";
    // (command, claim, subject when it differs from the command, reliable)
    let checks = [
        ("cargo test", T, "", true),
        (
            "cargo +nightly clippy --all-targets -- -D warnings",
            L,
            "",
            true,
        ),
        ("cargo build --release", B, "", true),
        ("cargo fmt --all --check", "Code is formatted", "", true),
        ("npm test", T, "", true),
        ("node --test test/a.test.js", T, "", true),
        ("make test", T, "", true),
        ("./gradlew check", T, "", true),
        ("pnpm run lint", L, "", true),
        ("yarn typecheck", Y, "", true),
        ("npm --prefix web run build", B, "", true),
        ("npx vitest run src/a.test.ts", T, "", true),
        ("pnpm exec playwright test", T, "", true),
        ("uv run pytest -q", T, "", true),
        ("python -m pytest tests", T, "", true),
        ("ruff check . && mypy src", Y, "mypy src", true),
        ("tsc --noEmit", Y, "", true),
        ("eslint .", L, "", true),
        ("go vet ./...", L, "", true),
        ("dotnet test", T, "", true),
        (
            "cd web && CI=1 npm test 2>&1",
            T,
            "cd web && CI=1 npm test",
            true,
        ),
        ("(cd web && jest > out.log)", T, "cd web && jest", true),
        ("cargo test && echo done", T, "cargo test", true),
        (
            "set -o pipefail; cargo test | tail -5",
            T,
            "cargo test",
            true,
        ),
        ("cargo test 2>&1 | tail -20", T, "cargo test", false),
        ("cargo test | head", T, "cargo test", false),
        ("npm test | grep -i fail", T, "npm test", false),
        ("npm test || true", T, "npm test", false),
        ("pytest; true", T, "pytest", false),
        ("pytest\necho finished", T, "pytest", false),
        ("test -f x || cargo test", T, "cargo test", false),
        (
            "cargo test 2>&1 | tail -5 # pipefail",
            T,
            "cargo test",
            false,
        ),
        (
            "cargo test pipefail | tail -5",
            T,
            "cargo test pipefail",
            false,
        ),
        ("set -o pipefail; cargo test | tail", T, "cargo test", true),
        ("echo $(cd x; cargo test)", T, "cargo test", false),
        ("timeout 60 cargo test", T, "", true),
        ("npm test;", T, "npm test", true),
        ("npm test\n", T, "npm test", true),
        ("npm test &", T, "npm test", false),
        (
            "git stash && npm test && git stash pop",
            T,
            "npm test",
            false,
        ),
        ("git status && npm test", T, "npm test", true),
        ("npm run -w web test", T, "", true),
        ("npm exec -- vitest run", T, "", true),
        ("npx cross-env CI=1 jest", T, "", true),
        ("npx -p typescript tsc --noEmit", Y, "", true),
        ("./gradlew.bat clean :app:test", T, "", true),
        ("python -m unittest", T, "", true),
        ("npm run test-unit", T, "", true),
        (
            "source v/activate && pytest",
            T,
            "source v/activate && pytest",
            true,
        ),
    ];
    for (command, claim, subject, reliable) in checks {
        let check = check_of(command).unwrap_or_else(|| panic!("not a check: {command}"));
        let subject = if subject.is_empty() { command } else { subject };
        assert_eq!(
            (
                check.claim.as_str(),
                check.subject.as_str(),
                check.exit_code_is_reliable
            ),
            (claim, subject, reliable),
            "{command}"
        );
    }
    for command in [
        "ls",
        "cargo fmt",
        "cargo run",
        "node server.js",
        "npm install",
        "npm run dev",
        "pytest --version",
        "git commit -m \"run cargo test && npm test\"",
        "echo 'cargo test'",
        "cat <<'EOF' > notes\ncargo test\nEOF",
        "# cargo test",
        r#"git commit -m "Document \"fmt && cargo test && clippy\" here""#,
        "git commit -m \"$(cat <<'EOF'\nSay \"x\";\ncargo test\nEOF\n)\"",
        "make -n test",
        "make -i test",
        "pytest -h",
        "npx tsc -v",
        "npx tsc --build --clean",
        "ruff check --fix-only",
        "npm run lint-fix",
        "pytest --co",
        "mvn verify -DskipTests",
        "gradlew check -x test",
        "ruff check --exit-zero .",
        "npm test --if-present",
        "npm run lint:fix",
        "npm run build:publish",
    ] {
        assert_eq!(check_of(command), None, "{command}");
    }
    assert_eq!(checks_of("cargo fmt --check && cargo test").len(), 2);
}

#[test]
fn a_pass_needs_a_test_that_passed() {
    let shows = |command: &str, output: &str| some_test_passed(&check_of(command).unwrap(), output);
    for (command, output) in [
        (
            "cargo test",
            "test result: ok. 3 passed; 0 failed; 0 ignored",
        ),
        ("go test ./...", "?   a/b [no test files]\nok  \ta/c\t0.1s"),
        ("npm test", "all 12 scenarios fine"),
        (
            "python -m unittest",
            "Ran 3 tests in 0.001s\n\nOK (skipped=1)",
        ),
    ] {
        assert!(shows(command, output), "{command}");
    }
    for (command, output) in [
        (
            "npx vitest run --passWithNoTests",
            "No test files found, exiting with code 0",
        ),
        ("npx jest", "Tests:       5 skipped, 5 total"),
        ("pytest", "5 skipped in 0.02s"),
        ("npm test", "===== 5 skipped in 0.02s ====="),
        ("go test ./...", "?   \ta/b\t[no test files]"),
        (
            "go test -run Nope ./...",
            "ok  \ta/b\t0.1s [no tests to run]",
        ),
        ("npx jest --clearCache", "Cleared C:/tmp/jest"),
        ("cargo nextest list", "a::b"),
        (
            "python -m unittest",
            "Ran 2 tests in 0.001s\n\nOK (skipped=2)",
        ),
    ] {
        assert!(!shows(command, output), "{command}");
    }
}

#[test]
fn a_check_counts_only_on_the_files_of_its_folder() {
    let base = tempfile::tempdir().unwrap();
    let root = base.path().join("app");
    for folder in ["app/web/src", "other project/tests"] {
        std::fs::create_dir_all(base.path().join(folder)).unwrap();
    }
    let at = |cwd: &str, command: &str| place(&root, &root.join(cwd), &check_of(command).unwrap());
    let outside = base
        .path()
        .join("other project/tests")
        .display()
        .to_string();
    for command in [
        "cd web && npm test".to_string(),
        format!("cd \"{}\" && npm test", root.join("web").display()),
        "npm --prefix . test && cd web && npm test".into(),
        "cd web && DATABASE_URL=postgres://u@h/db npm test".into(),
        "cd web && npx jest src/**/*.test.js --base-url=http://localhost:1/a".into(),
        "cd web && dotnet test /nologo".into(),
        "cd web && go test ./...".into(),
    ] {
        let check = checks_of(&command).pop().unwrap();
        assert_eq!(
            place(&root, &root, &check).as_deref(),
            Some("web"),
            "{command}"
        );
    }
    assert_eq!(at("web", "npm test").as_deref(), Some("web"));
    assert_eq!(at("", "npm test").as_deref(), Some(""));
    for command in [
        "cd .. && npm test".to_string(),
        "cd ~/x && npm test".into(),
        format!("pytest \"{outside}\""),
        "pytest ~/other/tests".into(),
        "pytest /tmp/other/tests".into(),
        "pytest $OTHER/tests".into(),
        "npm --prefix ~/other test".into(),
        "pytest ../other/*.py".into(),
        "pytest ..".into(),
    ] {
        assert_eq!(at("", &command), None, "{command}");
    }
}

#[test]
fn only_a_check_that_stands_alone_is_run_again() {
    for good in [
        "cargo test cart",
        "cd web && CI=1 npm test",
        "npm run test:unit",
    ] {
        assert!(can_rerun(good), "{good}");
    }
    for bad in [
        "",
        "ls",
        "cd web",
        "npm test -- \"$(echo ran > made.txt)\"",
        "cd $(./deploy.sh) && cargo test",
        "source v/activate && pytest",
        "TOKEN=[hidden] npm test",
        "npm test; rm x",
        "npm test `x`",
    ] {
        assert!(!can_rerun(bad), "{bad}");
    }
}

#[test]
fn redact_hides_secrets_and_nothing_else() {
    // Made-up values, each with the part that must disappear.
    let secrets = [
        ("key sk-ant-api03-AbCdEf0123456789xyz end", "AbCdEf"),
        ("ghp_0123456789abcdefghij0123456789abcd", "0123456789abcdef"),
        ("github_pat_11ABCDEFG0123456789_abcdefgh", "ABCDEFG"),
        ("aws AKIAIOSFODNN7EXAMPLE", "IOSFODNN"),
        ("xoxb-1234567890-abcdefghij", "1234567890"),
        ("Authorization: Bearer abc123def456ghi", "abc123"),
        (
            "jwt eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.c2lnbmF0dXJl",
            "eyJzdWIi",
        ),
        (
            "-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEA\n-----END RSA PRIVATE KEY-----",
            "MIIEow",
        ),
        ("-----BEGIN PRIVATE KEY-----\nMIIEowIBAAKCAQEA", "MIIEow"),
        ("OPENAI_API_KEY=abcd1234", "abcd1234"),
        ("export STRIPE_KEY='abcd 1234'", "1234"),
        ("TOKEN=abcd1234", "abcd1234"),
        ("DB_PASSWORD: hunter2", "hunter2"),
        (r#"{"client_secret": "s3cr3tvalue"}"#, "s3cr3t"),
        ("postgres://app:hunter2@localhost/db", "hunter2"),
        ("login --password hunter2", "hunter2"),
        ("SMTP_PASS=hunter2", "hunter2"),
        ("SECRET_KEY_BASE=hunter2", "hunter2"),
        ("AccountKey=hunter2", "hunter2"),
        ("x-api-key: hunter2", "hunter2"),
        ("curl -s -u admin:hunter2 https://x.dev", "hunter2"),
        ("mysql -u root -phunter2 shop", "hunter2"),
        ("PASS=hunter2 ./run", "hunter2"),
        ("DB_PASSPHRASE=hunter2", "hunter2"),
        ("Cookie: session=hunter2", "hunter2"),
        ("hf_abcdefghij0123456789KLMN", "abcdefghij"),
        (
            "https://abcdef0123456789abcdef@github.com/a/b",
            "abcdef0123",
        ),
        (r#"{\"password\":\"hunter2\"}"#, "hunter2"),
    ];
    for (text, secret) in secrets {
        let out = redact(text);
        assert!(
            out.contains("[hidden]") && !out.contains(secret),
            "{text} -> {out}"
        );
    }
    for text in [
        "test result: ok. 42 passed; 0 failed; 0 ignored",
        "commit 3f2a9c1d8e7b6a5f4c3d2e1f0a9b8c7d6e5f4a3b",
        r"C:\dev\task-management-system\src\token.rs:12:5",
        "/home/me/.ssh/known_hosts PWD=/c/dev/alibi",
        "error: unexpected token: brace",
        "max_tokens=4096 sort_key=name primary_key: id",
        "if token == expected { bearer authentication }",
        "API_KEY=$OPENAI_API_KEY TOKEN=",
    ] {
        assert_eq!(redact(text), text);
    }
}

#[test]
fn private_files_are_known_by_name() {
    for path in [
        ".env",
        ".envrc",
        ".env-prod",
        ".dev.vars",
        ".pgpass",
        "terraform.tfvars",
        "a/.env.local",
        "prod.env",
        "certs/server.PEM",
        "tls.key",
        "id_rsa",
        "id_ed25519",
        ".ssh/id_rsa.bak",
        "credentials",
        ".aws/credentials",
        "credentials.json",
        "my-credentials.yml",
        "secrets.toml",
        "service-account-prod.json",
        ".npmrc",
        ".netrc",
        "key.pem.",
        "key.pem::$DATA",
    ] {
        assert!(is_private(Path::new(path)), "{path}");
    }
    for path in [
        "src/env.rs",
        "environment.ts",
        "id_rsa.pub",
        "credentials.rs",
        "docs/secrets.md",
        "keys.json",
        "monkey",
        "README.md",
        ".gitignore",
    ] {
        assert!(!is_private(Path::new(path)), "{path}");
    }
}

#[test]
fn summarise_reads_the_common_runners() {
    let node = "✖ adds (0.5ms)\nℹ tests 3\nℹ pass 2\nℹ fail 1\nℹ duration_ms 70";
    let read = summarise("node --test", node, Some(1));
    assert_eq!(read, "node --test: 2 passed, 1 failed");
    let cases = [
        (
            "cargo test",
            "test result: ok. 3 passed; 0 failed; 0 ignored\ntest result: FAILED. 2 passed; 1 failed; 0 ignored",
            101,
            "cargo test: 5 passed, 1 failed",
        ),
        (
            "cd web && npm test",
            "Tests:       1 failed, 2 skipped, 42 passed, 45 total",
            1,
            "npm test: 42 passed, 1 failed",
        ),
        (
            "npx vitest run",
            "\x1b[2m      Tests \x1b[22m \x1b[32m43 passed\x1b[39m (43)",
            0,
            "npx vitest run: 43 passed",
        ),
        (
            "pytest",
            "===== 1 failed, 41 passed, 2 warnings in 0.52s =====",
            1,
            "pytest: 41 passed, 1 failed",
        ),
        ("pytest -q", "41 passed in 0.52s", 0, "pytest -q: 41 passed"),
        (
            "npx playwright test",
            "  1 failed\n    a.spec.ts\n  7 passed (12.3s)",
            1,
            "npx playwright test: 7 passed, 1 failed",
        ),
        (
            "go test ./...",
            "ok  \texample/a\t0.3s\nFAIL\texample/b\t0.1s",
            1,
            "go test ./...: 1 package ok, 1 failed",
        ),
        (
            "dotnet test",
            "Passed!  - Failed:     0, Passed:    12, Skipped:     0, Total:    12",
            0,
            "dotnet test: 12 passed",
        ),
        (
            "eslint .",
            "✖ 3 problems (2 errors, 1 warning)",
            1,
            "eslint .: 3 problems (2 errors, 1 warning), exit 1",
        ),
        (
            "ruff check",
            "All checks passed!",
            0,
            "ruff check: no issues",
        ),
        (
            "mypy .",
            "Found 2 errors in 1 file (checked 3 source files)",
            1,
            "mypy .: 2 errors, exit 1",
        ),
        (
            "tsc",
            "a.ts(1,1): error TS2304: x",
            2,
            "tsc: 1 error, exit 2",
        ),
        (
            "cargo clippy",
            "warning: unused\nwarning: `a` (lib) generated 1 warning",
            0,
            "cargo clippy: 1 warning",
        ),
        (
            "cargo build",
            "error[E0308]: mismatched types\nerror: could not compile `a`",
            101,
            "cargo build: 1 error, exit 101",
        ),
        ("make docs", "whatever", 0, "make docs: exit 0"),
    ];
    for (command, output, code, expected) in cases {
        assert_eq!(summarise(command, output, Some(code)), expected);
    }
    assert_eq!(summarise("make", "", None), "make: no exit code");
}
