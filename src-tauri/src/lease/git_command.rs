//! A coordination hint for direct PowerShell Git invocations. This does not
//! interpret scripts, aliases, interpolated strings or external programs.
use regex::Regex;
use std::sync::LazyLock;

pub(super) fn mutates(command: &str) -> bool {
    scan(command, true)
}

fn scan(command: &str, allow_wrapper: bool) -> bool {
    if !command
        .as_bytes()
        .windows(3)
        .any(|s| s.eq_ignore_ascii_case(b"git"))
    {
        return false;
    }
    static WORD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r##"#[^\r\n]*|[;\r\n|&(){}]|(?:'(?:[^']|'')*'|"(?:[^"`]|`.)*"|[^\s;'"|&(){}])+"##,
        )
        .unwrap()
    });
    let mut words = Vec::new();
    for token in WORD.find_iter(command) {
        let word = token.as_str();
        if matches!(word, ";" | "\r" | "\n" | "|" | "&" | "(" | ")" | "{" | "}") {
            if invocation(&words, allow_wrapper) {
                return true;
            }
            words.clear();
        } else if !word.starts_with('#') {
            words.push(word.trim_matches(['\'', '"']));
        }
    }
    invocation(&words, allow_wrapper)
}

fn invocation(words: &[&str], allow_wrapper: bool) -> bool {
    let words = match words {
        [var, "=", rest @ ..] if var.starts_with('$') => rest,
        [var, rest @ ..] if var.starts_with('$') && var.ends_with('=') => rest,
        _ => words,
    };
    let Some((&program, mut args)) = words.split_first() else {
        return false;
    };
    let program = if program.starts_with('$') {
        program.split_once('=').map_or(program, |(_, name)| name)
    } else {
        program
    };
    let name = program.rsplit(['/', '\\']).next().unwrap_or_default();
    // Codex reports the Windows executable and its quoted command line
    // in commandExecution events. Unwrap one level, without executing it.
    if allow_wrapper
        && ["powershell.exe", "pwsh.exe", "powershell", "pwsh"]
            .iter()
            .any(|shell| name.eq_ignore_ascii_case(shell))
    {
        if let Some(i) = args
            .iter()
            .position(|a| a.eq_ignore_ascii_case("-command") || a.eq_ignore_ascii_case("-c"))
        {
            return scan(&args[i + 1..].join(" "), false);
        }
    }
    if !name.eq_ignore_ascii_case("git") && !name.eq_ignore_ascii_case("git.exe") {
        return false;
    }
    while let Some((&flag, rest)) = args.split_first() {
        if !flag.starts_with('-') {
            break;
        }
        args = match flag {
            "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace" | "--config-env" => {
                rest.get(1..).unwrap_or_default()
            }
            "--help" | "--version" => return false,
            _ => rest,
        };
    }
    let Some((&verb, options)) = args.split_first() else {
        return false;
    };
    let options = options.split(|a| *a == "--").next().unwrap_or_default();
    match verb {
        "branch" | "tag" => {
            !options.iter().any(|arg| {
                matches!(
                    *arg,
                    "--list"
                        | "-l"
                        | "--show-current"
                        | "--contains"
                        | "--merged"
                        | "--no-merged"
                        | "--points-at"
                )
            }) && options.iter().any(|arg| {
                !arg.starts_with('-')
                    || matches!(
                        *arg,
                        "-d" | "-D" | "-m" | "-M" | "--delete" | "--move" | "--unset-upstream"
                    )
            })
        }
        "worktree" => matches!(
            options.first(),
            Some(&("add" | "move" | "remove" | "prune" | "repair" | "lock" | "unlock"))
        ),
        "stash" => !matches!(options.first(), Some(&("list" | "show"))),
        "remote" => matches!(
            options.first(),
            Some(&("add" | "remove" | "rm" | "rename" | "set-url" | "prune" | "update"))
        ),
        "submodule" => matches!(
            options.first(),
            Some(&("add" | "init" | "deinit" | "update" | "sync"))
        ),
        "clean" => {
            !options.contains(&"--dry-run")
                && !options
                    .iter()
                    .any(|arg| arg.starts_with('-') && !arg.starts_with("--") && arg.contains('n'))
        }
        "sparse-checkout" => !matches!(options.first(), Some(&("list" | "check-rules"))),
        "symbolic-ref" => {
            options.contains(&"--delete")
                || options.contains(&"-d")
                || options.iter().filter(|o| !o.starts_with('-')).count() > 1
        }
        "apply" => {
            options.contains(&"--apply")
                || !options
                    .iter()
                    .any(|arg| matches!(*arg, "--check" | "--stat" | "--numstat" | "--summary"))
        }
        "reflog" => matches!(
            options.first(),
            Some(&("delete" | "drop" | "expire" | "write"))
        ),
        "add" | "am" | "bisect" | "checkout" | "checkout-index" | "cherry-pick" | "commit"
        | "fetch" | "gc" | "init" | "merge" | "mv" | "prune" | "pull" | "push" | "read-tree"
        | "rebase" | "reset" | "restore" | "revert" | "rm" | "stage" | "switch"
        | "update-index" | "update-ref" => !options.contains(&"--dry-run"),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::mutates;

    #[test]
    fn identifies_direct_git_writes_without_matching_quoted_text() {
        for command in [
            "git reset --hard",
            r#""C:\WINDOWS/System32/WindowsPowerShell/v1.0\powershell.exe" -Command "git reset --hard""#,
            r#"pwsh -NoProfile -c 'git status; git add src/file.rs'"#,
            "$null = git commit -m 'msg'",
            "$null=git add -- --dry-run",
            "git symbolic-ref HEAD refs/heads/other",
            "git status; git -C 'my repo' push",
            "git branch -D topic",
            "if ($ok) {git -c core.autocrlf=false commit -m 'save'}",
            r#"& "C:\Program Files\Git\cmd\git.exe" checkout main"#,
            "git diff | git apply -",
            "git worktree remove other",
            "git clean -fd",
            "git status\ngit restore --staged .",
            "git stash pop",
        ] {
            assert!(mutates(command), "{command}");
        }
        for command in [
            "git status --short",
            r#""C:\Windows\powershell.exe" -Command "git status --short""#,
            r#"pwsh -c "Write-Output 'git commit'""#,
            "git -C 'my repo' diff -- path",
            "git log --oneline",
            "git branch --show-current",
            "git symbolic-ref --short HEAD",
            "git sparse-checkout list",
            "git worktree list",
            "git tag --list pattern",
            "git clean -nd",
            "git stash list",
            "Write-Output 'example; git commit'",
            "# git reset --hard\nGet-Content file",
            "git apply --check foo",
        ] {
            assert!(!mutates(command), "{command}");
        }
    }
}
