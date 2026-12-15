//! Run the installed entry point in a terminal and check what the owner sees.

mod support;

use std::thread;
use std::time::{Duration, Instant};

use support::{Screen, assert_reaped, assert_stopped, check_frame};

const NESTED: &str = r#"[
    {"team":"garden","kind":"member","state":"working"},
    {"team":"garden/cuttings","kind":"team","state":"running"},
    {"team":"garden/cuttings","kind":"member","state":"idle"},
    {"team":"garden/cuttings/basil","kind":"team","state":"stopped"},
    {"team":"garden/cuttings/basil","kind":"role","state":"not started"},
    {"team":"orchard/pippin","kind":"team","state":"stopped"}
]"#;

const SLOW: &str = r#"
    printf '%s\n' "$$" > slow.pid
    sleep 30 &
    printf '%s\n' "$!" > descendant.pid
    wait
"#;

#[test]
fn empty_status_on_needs_you_does_not_claim_an_all_clear() {
    let screen = Screen::new();
    screen.status_script("printf '[]\\n'");
    screen.start(60, 24, &[]);

    let frame = screen.wait_for("0 trees found");
    assert!(frame.contains("No local trees found"), "{frame}");
    assert!(
        frame.contains("Messages, blocked members and reviews"),
        "{frame}"
    );
    assert!(!frame.contains("Nothing needs you"), "{frame}");
    check_frame(&frame, 60, 24);
    screen.assert_calls(1);
    screen.input(&["q"]);
    screen.check_shell(0);
}

#[test]
fn nested_rows_count_each_root_once_and_refresh_without_input() {
    let screen = Screen::new();
    screen.write("status.json", NESTED);
    screen.status_script("cat status.json");
    screen.start(120, 36, &[]);

    let frame = screen.wait_for("2 trees found");
    check_frame(&frame, 120, 36);
    screen.assert_calls(1);
    screen.write(
        "status.json",
        r#"[{"team":"garden","kind":"member","state":"idle"}]"#,
    );
    screen.wait_for("1 tree found");
    screen.assert_calls(2);
    screen.input(&["q"]);
    screen.check_shell(0);
}

#[test]
fn partial_status_keeps_usable_roots_without_showing_child_diagnostics() {
    let screen = Screen::new();
    screen.status_script(
        r#"printf '%s\n' '[
            {"team":"garden","kind":"member","state":"idle","detail":"secret-detail"}
        ]'
        printf '\033[2Jsecret-stderr\n' >&2
        exit 1"#,
    );
    screen.start(200, 60, &[]);

    let frame = screen.wait_for("Partial status");
    assert!(frame.contains("1 tree found"), "{frame}");
    assert!(!frame.contains("secret-"), "{frame}");
    assert!(!frame.contains('\x1b'), "{frame}");
    check_frame(&frame, 200, 60);
    screen.assert_calls(1);
    screen.input(&["q"]);
    screen.check_shell(0);
}

#[test]
fn unreadable_child_on_success_still_makes_status_partial() {
    let screen = Screen::new();
    screen.status_script(
        r#"printf '%s\n' '[
            {"team":"garden/ferns","kind":"team","state":"unreadable"}
        ]'"#,
    );
    screen.start(60, 24, &[]);
    let frame = screen.wait_for("Partial status");
    assert!(frame.contains("1 tree found"), "{frame}");
    assert!(frame.contains("1 unreadable team"), "{frame}");
    screen.input(&["q"]);
    screen.check_shell(0);
}

#[test]
fn malformed_rows_do_not_hide_good_rows_or_add_phantom_trees() {
    let screen = Screen::new();
    screen.status_script(
        r#"printf '%s\n' '[
            {"team":"garden","kind":"role","state":"not started"},
            {"team":"orchard//pippin","kind":"team","state":"stopped"},
            {"team":null,"kind":"member","state":"working"},
            ["greenhouse","member","working"]
        ]'"#,
    );
    screen.start(60, 24, &[]);
    let frame = screen.wait_for("Partial status");
    assert!(frame.contains("1 tree found"), "{frame}");
    screen.input(&["q"]);
    screen.check_shell(0);
}

#[test]
fn failed_status_without_rows_is_not_reported_as_an_empty_registry() {
    let screen = Screen::new();
    screen.status_script("printf '[]\\n'; exit 1");
    screen.start(60, 24, &[]);
    let frame = screen.wait_for("Status unavailable");
    assert!(!frame.contains("0 trees found"), "{frame}");
    screen.input(&["q"]);
    screen.check_shell(0);
}

#[test]
fn malformed_output_is_an_error_and_the_next_pass_recovers() {
    let screen = Screen::new();
    screen.write("status.json", "[");
    screen.status_script("cat status.json; printf 'hidden-diagnostic\\n' >&2");
    screen.start(60, 24, &[]);

    let frame = screen.wait_for("invalid status JSON");
    assert!(!frame.contains("0 trees found"), "{frame}");
    assert!(!frame.contains("hidden-diagnostic"), "{frame}");
    screen.write("status.json", "[]");
    screen.wait_for("0 trees found");
    screen.assert_calls(2);
    screen.input(&["q"]);
    screen.check_shell(0);
}

#[test]
fn missing_brg_cannot_fall_through_to_the_callers_path() {
    let screen = Screen::new();
    screen.start(60, 24, &[]);
    let frame = screen.wait_for("brg was not found on PATH");
    assert!(!frame.contains("0 trees found"), "{frame}");
    screen.assert_calls(0);
    screen.input(&["q"]);
    screen.check_shell(0);
}

#[test]
fn full_and_partial_member_contexts_never_invoke_brg() {
    for env in [
        &[
            ("BORGCHART_TEAM", "garden"),
            ("BORGCHART_MEMBER", "keeper"),
            ("BORGCHART_INCARNATION", "example-start"),
        ][..],
        &[("BORGCHART_TEAM", "garden")],
        &[("BORGCHART_MEMBER", "keeper")],
        &[("BORGCHART_INCARNATION", "example-start")],
        &[("BORGCHART_ROLE", "keeper")],
        &[("BORGCHART_NOTES", "/example/notes")],
        &[("BORGCHART_PARENT", "garden/keeper")],
    ] {
        let screen = Screen::new();
        screen.status_script("printf '[]\\n'");
        screen.start(60, 24, env);
        let frame = screen.wait_for("outside a borgchart team");
        assert!(!frame.contains("Needs you"), "{frame}");
        screen.check_shell(1);
        screen.assert_calls(0);
    }
}

#[test]
fn redirected_stdout_refuses_before_touching_the_terminal_or_brg() {
    let screen = Screen::new();
    screen.status_script("printf '[]\n'");
    screen.start(60, 24, &[("HUD_REDIRECT_STDOUT", "1")]);
    screen.wait_for("run brg-hud in an interactive terminal");
    screen.check_shell(1);
    screen.assert_no_stdout();
    screen.assert_calls(0);
}

#[test]
fn slow_status_does_not_block_resize_or_ctrl_c_and_is_reaped() {
    let screen = Screen::new();
    screen.status_script(SLOW);
    screen.start(60, 24, &[]);
    let pid = screen.wait_for_pid("slow.pid");
    let descendant = screen.wait_for_pid("descendant.pid");
    screen.wait_for("Reading status");
    let resized_at = Instant::now();
    screen.resize(120, 36);
    screen.wait_until(
        "loading frame with footer on the resized bottom row",
        |frame| {
            frame.contains("Reading status")
                && frame.lines().count() == 36
                && frame.lines().last().is_some_and(|line| line.contains("q"))
        },
    );
    assert!(resized_at.elapsed() < Duration::from_secs(1));

    // Another refresh becomes due while this pass is still in flight.
    thread::sleep(Duration::from_millis(2150));
    screen.assert_calls(1);
    let quit_at = Instant::now();
    screen.input(&["C-c"]);
    screen.check_shell(0);
    assert!(quit_at.elapsed() < Duration::from_secs(1));
    assert_reaped(pid);
    assert_stopped(descendant);
}

#[test]
fn a_slow_status_read_times_out_even_when_its_pipes_are_closed() {
    let screen = Screen::new();
    screen.status_script("printf '%s\n' \"$$\" > slow.pid; exec 1>&- 2>&-; exec sleep 30");
    screen.start(60, 24, &[]);
    let pid = screen.wait_for_pid("slow.pid");
    screen.wait_for("Status read timed out");
    assert_reaped(pid);
    screen.input(&["q"]);
    screen.check_shell(0);
}

#[test]
fn either_child_stream_exceeding_its_limit_cannot_produce_a_result() {
    for redirect in ["", " >&2"] {
        let screen = Screen::new();
        screen.status_script(&format!(
            "head -c 8388608 /dev/zero{redirect}\nprintf '[]\\n'"
        ));
        screen.start(60, 24, &[]);
        let frame = screen.wait_for("Status output exceeded its limit");
        assert!(!frame.contains("0 trees found"), "{frame}");
        screen.input(&["q"]);
        screen.check_shell(0);
    }
}
