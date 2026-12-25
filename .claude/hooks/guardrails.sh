#!/bin/sh
# Agent guardrails for quantick. See .claude/hooks/README.md.
#
#   worktree-guard    PreToolUse on Edit|Write|NotebookEdit. Denies a write
#                     to tracked source in the main checkout, whatever it has
#                     checked out ("one goal, one worktree"), and any write to
#                     the owner's private files.
#   pr-gate           PreToolUse on Bash|PowerShell. Denies destructive
#                     commands (see `deny_destructive`), an agent's write of
#                     `code-review-ok`, a `gh api` merge or un-draft, and a
#                     non-draft `gh pr create`, `gh pr ready` and `gh pr
#                     merge` until a current `code-review-ok` matches the
#                     exact change; an `implement` branch owes it before any
#                     PR, draft included. A merge is only head-pinned
#                     auto-merge into main; `ci-ok` holds it until CI is
#                     green. Ready also wants full CI (every job in
#                     FULL_CI_CHECKS) green at the exact HEAD, read by the
#                     sibling `full_ci.sh`. Fails closed at its own deadline.
#   review-verdict    PostToolUse on SubagentHandback, and SubagentStop.
#                     Records `code-review-ok` from a review subagent's
#                     verdict line, so the agent never writes it.
#
# What `shell_statements` can and cannot see is listed where it is defined and
# in README.md; every spelling it claims has a case in guardrails_test.sh, and
# every spelling it does not is written down rather than half-handled.
#
# Every mode filters the tool payload itself rather than relying on the hook
# config's `if` matcher: a matcher that silently fails to match would leave a
# gate that looks armed and is not, and the filtering is covered by
# guardrails_test.sh either way.
#
# Fail-open by design, with one exception: pr-gate refuses a gated command its
# deep check cannot finish by GATE_DEADLINE_SECONDS. Anything else this script
# cannot determine exits 0 and the normal permission flow applies. A guardrail
# that blocks the session over its own bugs is worse than no guardrail.
#
# POSIX sh, no jq: it runs under Git Bash on Windows, under dash in CI.

set -u

# The branch that is never worked on directly, and the base every branch is
# cut from and measured against.
MAIN_BRANCH="main"
# The one review an `implement` branch owes, recorded after the code-review
# skill ran over the change and before any PR, draft included, is opened.
IMPLEMENT_MARKER="code-review-ok"

# What ceremony a branch declared, written by the `implement` skill into the
# per-branch git dir as `<branch> implement` and never committed. The name
# predates the retired `mission` skill. A declaration naming another branch
# is no declaration, so a reused worktree cannot inherit one.
TIER_FILE_NAME="mission-tier"
# The one tier the file may hold. Anything else is no declaration at all.
IMPLEMENT_TIER="implement"

mode="${1:-}"
input=$(cat)

# --- shared helpers ---------------------------------------------------------

# Pull one string field out of the hook's stdin JSON. Good enough for the flat
# fields we need (`file_path`, `command`, `cwd`); not a JSON parser.
json_string_field() {
    printf '%s' "$input" |
        tr -d '\n' |
        sed -n "s/.*\"$1\"[[:space:]]*:[[:space:]]*\"\(\([^\"\\\\]\|\\\\.\)*\)\".*/\1/p" |
        head -n 1
}

# JSON escapes a Windows path as C:\\src\\x. Undo that and speak one slash.
normalize_path() {
    printf '%s' "$1" | sed 's|\\\\|/|g; s|\\|/|g'
}

# Every file an edit tool targets. Claude's Write/Edit payloads carry one
# `file_path`; Codex's apply_patch payload carries the patch in `command`.
# Keep the translation here so both hosts reach the same policy functions.
edit_paths() {
    edit_file=$(json_string_field file_path)
    if [ -n "$edit_file" ]; then
        printf '%s\n' "$edit_file"
        return 0
    fi

    edit_patch=$(json_string_field command)
    [ -n "$edit_patch" ] || return 0
    printf '%s' "$edit_patch" |
        sed 's/\\r\\n/\
/g; s/\\n/\
/g' |
        sed -n 's/^\*\*\* \(Add\|Update\|Delete\) File: //p; s/^\*\*\* Move to: //p'
}

# Codex patch headers may be relative to the hook's cwd; Claude normally sends
# absolute file paths. Resolve both into the spelling the existing checks use.
absolute_edit_path() {
    edit_path=$(normalize_path "$1")
    case "$edit_path" in
        /* | ?:/*) printf '%s' "$edit_path" ;;
        *)
            edit_cwd=$(normalize_path "$(json_string_field cwd)")
            [ -d "$edit_cwd" ] || edit_cwd=$(normalize_path "$(pwd -P)")
            printf '%s/%s' "${edit_cwd%/}" "$edit_path"
            ;;
    esac
}

# Walk up to the first directory that exists: a Write targets a file that does
# not exist yet, and may create its parents too.
nearest_existing_dir() {
    d=$(dirname "$1")
    while [ ! -d "$d" ]; do
        p=$(dirname "$d")
        [ "$p" != "$d" ] || return 1
        d="$p"
    done
    printf '%s' "$d"
}

deny() {
    printf '{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":%s}}\n' "$1"
    exit 0
}

# Neither a denial nor a silent pass: the gate could not determine something it
# is supposed to check, and says so where a human will read it.
#
# The file's fail-open rule is kept — `ask` blocks nothing a human does not
# block. What it refuses to do is fail open *silently*. An unreachable GitHub
# is the difference between "this branch has no open findings" and "nobody
# knows whether it has any", and a gate that prints the same nothing for both
# has taught its reader that silence means clean.
ask() {
    printf '{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"ask","permissionDecisionReason":%s}}\n' "$1"
    exit 0
}

# Raw JSON string `$1`, the payload's `command`, as the shell reads it: the
# escapes undone, so quotes and line breaks are real before anything splits.
json_command() {
    printf '%s' "$1" | awk '
        { s = s $0 }
        END {
            n = length(s)
            for (i = 1; i <= n; i++) {
                c = substr(s, i, 1)
                if (c != "\\" || i == n) { out = out c; continue }
                e = substr(s, ++i, 1)
                if (e == "n") out = out "\n"
                else if (e == "t") out = out "\t"
                else if (e == "r") out = out ""
                else if (e == "u") {
                    h = tolower(substr(s, i + 1, 4))
                    if (h == "0026") out = out "&"
                    else if (h == "003c") out = out "<"
                    else if (h == "003e") out = out ">"
                    else if (h == "0027") out = out "\047"
                    else { out = out "\\u" substr(s, i + 1, 4) }
                    i += 4
                }
                else out = out e
            }
            printf "%s", out
        }'
}

# Every statement the command `$1` would run, one per line, each starting at
# its command word. This is what the gate matches, so a gated command is seen
# wherever the shell would run it and nowhere it is merely mentioned:
#
#   split on `&&`, `||`, `;`, `|`, `&`, `(`, `)`, a backtick and a line break,
#     but never inside quotes (`$'...'` too), arithmetic `((...))` or a
#     redirect such as `>|`, `>&` or `&>`, so a commit message naming
#     `gh pr merge` stays one statement that runs `git`;
#   a heredoc body is data, inside `"$(cat <<EOF ...)"` too, unless a shell
#     or `source` named unquoted on the same line could read it; it is printed
#     as `#data <owner> <body>` for the caller's fallback;
#   control-flow keywords, `{`, `!`, `function NAME`, `coproc`, leading
#     redirects, the wrappers `time`, `nohup`, `winpty`, `exec`, `command`,
#     `builtin`, `sudo`, `env`, `timeout`, `nice`, `stdbuf` with their options,
#     option arguments and duration, and `VAR=value` words are stripped;
#   a command word spelled with quotes, `$'...'`, as a path or with `.exe` is
#     reduced to its lower-case name, `gh`'s flags before its subcommand move
#     after it, and `gh pr new` reads as `gh pr create`;
#   `bash -c '...'` (any shell, any option cluster with `c`), `env -S`,
#     `cmd /c`, `pwsh -c` and `eval` are unwrapped and their script split the
#     same way.
#
# A statement that writes the review marker also prints `#writes-marker`: a
# redirect to it, a file-writing tool or interpreter naming it, or an
# assignment naming it. The name is compared unquoted, without braces and
# case-insensitively, and a glob on the `code-review` stem counts.
#
# Beside the statements it prints what `deny_destructive` judges: `#cd <dir>`,
# `#(` and `#)` to follow the working directory, `#assign <word>` for a
# stripped assignment or redirect, and what `judge_git` finds.
#
# This is recognition, not proof: `pr_gate` asks rather than passes when a
# gated spelling survives in text this did not recognise as a statement.
shell_statements() {
    printf '%s' "$1" | awk '
        function trim(t) { sub(/^[ \t]+/, "", t); sub(/[ \t]+$/, "", t); return t }
        # Lower-cased: Windows resolves `GH.exe` to `gh.exe`.
        function base(w) {
            w = tolower(w)
            sub(/^.*[\/\\]/, "", w)
            if (substr(w, length(w) - 3) == ".exe") w = substr(w, 1, length(w) - 4)
            return w
        }
        function is_shell(w) { return w ~ /^(sh|bash|dash|zsh|ksh|ash)$/ }
        # The character that closes quote state `q`; `$` is `$'"'"'...'"'"'`.
        function closer(q) { return q == "$" ? "\047" : q }
        # Split `t` into words[1..nw], quotes kept, quote-aware.
        function words_of(t,    i, n, c, q, w, nw) {
            delete words
            n = length(t); q = ""; w = ""; nw = 0
            for (i = 1; i <= n; i++) {
                c = substr(t, i, 1)
                if (q != "") {
                    if (q != "\047" && c == "\\" && i < n) { w = w c substr(t, ++i, 1); continue }
                    if (c == closer(q)) q = ""
                    w = w c; continue
                }
                if (c == "\\" && i < n) { w = w c substr(t, ++i, 1); continue }
                if (c == "$" && substr(t, i + 1, 1) == "\047") { q = "$"; w = w c "\047"; i++; continue }
                if (c == "\047" || c == "\"") { q = c; w = w c; continue }
                if (c == " " || c == "\t") { if (w != "") words[++nw] = w; w = ""; continue }
                w = w c
            }
            if (w != "") words[++nw] = w
            return nw
        }
        # What the shell passes for word `w`: quotes removed, escapes applied.
        # `$'"'"'...'"'"'` keeps only what its escapes spell literally.
        function unquote(w,    i, n, c, q, out) {
            n = length(w); q = ""; out = ""
            for (i = 1; i <= n; i++) {
                c = substr(w, i, 1)
                if (q == "\047") { if (c == q) q = ""; else out = out c; continue }
                if (q == "$") {
                    if (c == "\\" && i < n) { out = out substr(w, ++i, 1); continue }
                    if (c == "\047") q = ""; else out = out c
                    continue
                }
                if (q == "\"") {
                    if (c == "\\" && i < n && index("\"\\$`", substr(w, i + 1, 1))) { out = out substr(w, ++i, 1); continue }
                    if (c == q) q = ""; else out = out c
                    continue
                }
                if (c == "\\" && i < n) { out = out substr(w, ++i, 1); continue }
                if (c == "$" && substr(w, i + 1, 1) == "\047") { q = "$"; i++; continue }
                if (c == "\047" || c == "\"") { q = c; continue }
                out = out c
            }
            return out
        }
        function names_marker(w) {
            w = tolower(unquote(w)); gsub(/[{},]/, "", w)
            return w ~ /code-review-ok/ || w ~ /code-review[^ ]*[*?[]/
        }
        function is_redirect(w) { return w ~ /^[0-9]*(&?>>?|>[|&]|<&?|<>|&>>?)/ }
        # True when option word `o` carries message text: `-m`, `-b`, `-t`,
        # `-n`, or any prefix git or gh accepts of `--message`, `--body`,
        # `--title` or `--notes`.
        function msg_opt(o,    n) {
            n = unquote(o); sub(/=.*/, "", n)
            if (n ~ /^-[mbtn]$/) return 1
            if (n !~ /^--./) return 0
            n = substr(n, 3)
            return index("message", n) == 1 || index("body", n) == 1 || index("title", n) == 1 || index("notes", n) == 1
        }
        # True when words[k..nw] write the marker.
        function writes_marker(k, nw,    j, w, u, p, tgt, b, text, inplace) {
            for (j = k; j <= nw; j++) {
                w = words[j]
                gsub("\"[^\"]*\"|\047[^\047]*\047", "", w)
                if (!index(w, ">")) continue
                u = unquote(words[j]); p = index(u, ">")
                tgt = substr(u, p + 1); sub(/^[>|&]/, "", tgt)
                if (tgt == "" && j < nw) tgt = words[j + 1]
                if (names_marker(tgt)) return 1
            }
            # Any program naming the marker may write it, unless it is a known
            # reader. `git` and `gh pr|issue|release|gist` carry messages, so
            # for them an option naming it counts, attached (`--out=...`) or as
            # the next word, unless that option carries message text.
            b = base(unquote(words[k]))
            for (j = k + 1; j <= nw; j++) if (b == "sed" && words[j] ~ /^(-[a-z]*i|--in-place)/) inplace = 1
            if (!inplace && b ~ /^(cat|head|tail|less|more|ls|stat|wc|grep|egrep|fgrep|rg|test|\[|file|md5sum|sha1sum|sha256sum|rm|diff|cmp|echo|printf)$/) return 0
            text = b == "git" || (b == "gh" && tolower(unquote(words[k + 1])) ~ /^(pr|issue|release|gist)$/)
            for (j = k + 1; j <= nw; j++)
                if (names_marker(words[j]) && (!text ||
                    (unquote(words[j]) ~ /^-/ && !msg_opt(words[j])) ||
                    (unquote(words[j]) !~ /^-/ && unquote(words[j - 1]) ~ /^-[^=]*$/ && !msg_opt(words[j - 1])))) return 1
            return 0
        }
        # Print what the git call whose arguments start at words[j] destroys:
        # `#force`, `#push-main` and `#no-verify` outright, `#push <dir>` when
        # the branch checked out there names the target, `#discard <dir>` when
        # it throws away the changes of the checkout there.
        function judge_git(j, nw,    w, dir, verb, pos, n, staged, tree) {
            dir = "."; w = ""
            for (; j <= nw && (w = unquote(words[j])) ~ /^-/; j++) {
                if (w == "-C" || w == "--work-tree") dir = unquote(words[++j])
                else if (w ~ /^--work-tree=/) dir = substr(w, 13)
                else if (w ~ /^(-c|--git-dir|--namespace|--config-env)$/) j++
            }
            verb = w; pos = 0; n = 0; staged = 0; tree = 0
            for (j++; j <= nw; j++) {
                if (is_redirect(words[j])) { if (words[j] ~ /[<>&]$/) j++; continue }
                w = unquote(words[j])
                if (verb == "push") {
                    if (w ~ /^--for/ || w ~ /^-[a-zA-Z]*f/) print "#force"
                    else if (w ~ /^--(all|branches|mirror)$/) print "#push-main"
                    else if (w ~ /^(-o|--push-option|--receive-pack|--exec|--repo)$/) j++
                    else if (w !~ /^-/ && ++pos > 1) {
                        if (sub(/^\+/, "", w)) print "#force"
                        if (w == "HEAD" || w == "@") { print "#push " dir; continue }
                        sub(/^.*:/, "", w); sub(/^(refs\/)?heads\//, "", w)
                        if (w == "main" || w == "" || w == "*") print "#push-main"
                    }
                } else if (verb == "commit") {
                    if (w ~ /^--no-veri/ || w ~ /^-[^-mFCctSu]*n/) print "#no-verify"
                    else if (w ~ /^-[^-mFCctSu]*[mFCct]$/ || w ~ /^--(message|file|author|date|trailer)$/) j++
                } else if (verb == "reset") { if (w ~ /^--ha/) n = 1 }
                else if (verb == "clean") { if (w ~ /^--f/ || w ~ /^-[^-e]*f/) n = 1 }
                else if (verb == "checkout" || verb == "restore") {
                    if (w ~ /^(\.\/?|:\/|\*)$/) n = 1
                    if (w ~ /^(--staged|-S)$/) staged = 1
                    if (w ~ /^(--worktree|-W|-SW|-WS)$/) tree = 1
                }
            }
            if (verb == "push" && pos < 2) print "#push " dir
            if (n && !(verb == "restore" && staged && !tree)) print "#discard " dir
        }
        # The words after words[j] as one script, for an unwrapped wrapper.
        function tail_from(j, nw,    rest) {
            rest = ""
            for (; j <= nw; j++) rest = rest " " words[j]
            return rest
        }
        # Judge what a double-quoted `$( )` or backtick in `t` runs. Its
        # statements print as `#in <statement>`, for `owner_harm` alone.
        function judge_quoted(t, depth,    i, j, n, c, q, p) {
            n = length(t); q = ""
            for (i = 1; i <= n; i++) {
                c = substr(t, i, 1)
                if (q != "\047" && c == "\\") { i++; continue }
                if (q == "" && (c == "\047" || c == "\"")) { q = c; continue }
                if (c == q) { q = ""; continue }
                if (q != "\"") continue
                if (c == "`") { for (j = i + 1; j <= n && substr(t, j, 1) != "`"; j++) ; i++ }
                else if (c == "$" && substr(t, i + 1, 1) == "(" && substr(t, i + 2, 1) != "(") {
                    p = 1; i += 2
                    for (j = i; j <= n; j++) {
                        c = substr(t, j, 1)
                        if (c == "(") p++
                        else if (c == ")" && --p == 0) break
                    }
                } else continue
                quoted++; print "#("
                split_all(substr(t, i, j - i), depth + 1)
                print "#)"; quoted--
                i = j
            }
        }
        # Print statement `t` from its command word, or split what it unwraps.
        function emit(t, depth,    nw, k, w, b, o, cmd, j, rest, opts, assign, sub_n, via_xargs) {
            t = trim(t)
            if (t == "") return
            if (depth < 8) judge_quoted(t, depth)
            nw = words_of(t)
            k = 1; assign = 0; via_xargs = 0
            while (k <= nw) {
                w = unquote(words[k]); b = base(w)
                if (w ~ /^(\{|!|if|then|else|elif|do|while|until|coproc)$/) { k++; continue }
                if (w == "function") { k += 2; continue }
                if (is_redirect(words[k])) {
                    print "#assign " words[k] " " words[k + 1]
                    if (names_marker(words[k]) || (words[k] ~ />$/ && names_marker(words[k + 1]))) assign = 1
                    k += (words[k] ~ /[<>&]$/) ? 2 : 1
                    continue
                }
                if (w ~ /^[A-Za-z_][A-Za-z0-9_]*=/) { print "#assign " words[k]; if (names_marker(w)) assign = 1; k++; continue }
                if (b ~ /^(time|nohup|winpty|exec|command|builtin|sudo|env|timeout|nice|stdbuf|xargs)$/) {
                    if (b == "xargs") via_xargs = 1
                    k++
                    while (k <= nw && words[k] ~ /^-/) {
                        o = words[k]; k++
                        if (o == "--") break
                        if (b == "env" && (o ~ /^-S/ || o ~ /^--split-string/)) {
                            if (o == "-S" || o == "--split-string") rest = unquote(words[k++])
                            else { rest = o; sub(/^(-S|--split-string=)/, "", rest); rest = unquote(rest) }
                            if (depth < 8) split_all(rest tail_from(k, nw), depth + 1)
                            return
                        }
                        if (o ~ /^--(unset|chdir|signal|kill-after|user|group|adjustment|input|output|error|prompt|other-user|close-from|host|max-args|max-lines|max-procs|max-chars|delimiter|arg-file|replace|eof)$/) k++
                        else if ((b == "xargs" && o ~ /^-[InLPsdEa]$/) ||
                            (b == "env" && o ~ /^-[uCP]$/) || (b == "exec" && o == "-a") ||
                            (b == "sudo" && o ~ /^-[ugCDhprtU]$/) || (b == "timeout" && o ~ /^-[sk]$/) ||
                            (b == "nice" && o == "-n") || (b == "stdbuf" && o ~ /^-[ioe]$/)) k++
                    }
                    if (b == "timeout" && k <= nw) k++
                    continue
                }
                break
            }
            if (assign) print "#writes-marker"
            # Nothing but assignments: the statement itself, as written.
            if (k > nw) { print (quoted ? "#in " : "") t; return }
            if (writes_marker(k, nw)) print "#writes-marker"
            cmd = base(unquote(words[k]))
            if (cmd == "git") judge_git(k + 1, nw)
            if (cmd == "cd" || cmd == "pushd") print "#cd " unquote(words[k + (words[k + 1] == "--") + 1])
            if (depth < 8 && is_shell(cmd)) {
                for (j = k + 1; j <= nw; j++) {
                    if (words[j] ~ /^-[A-Za-z]*c[A-Za-z]*$/) {
                        if (words[j + 1] == "--") j++
                        if (j < nw) split_all(unquote(words[j + 1]), depth + 1)
                        return
                    }
                    if (words[j] ~ /^([-+]o|[-+]O|--rcfile|--init-file)$/) { j++; continue }
                    if (words[j] !~ /^[-+]/) break
                }
            }
            # Windows shells: `cmd /c ...` and `pwsh -c ...` run their rest.
            if (depth < 8 && cmd == "cmd")
                for (j = k + 1; j <= nw; j++)
                    if (tolower(unquote(words[j])) ~ /^\/\/?[ck]$/) { split_all(unquote(tail_from(j + 1, nw)), depth + 1); return }
            if (depth < 8 && cmd ~ /^(pwsh|powershell)$/)
                for (j = k + 1; j <= nw; j++)
                    if (tolower(words[j]) ~ /^-(c|command)$/) { split_all(unquote(tail_from(j + 1, nw)), depth + 1); return }
            if (depth < 8 && cmd == "eval") {
                rest = ""
                for (j = k + 1; j <= nw; j++) rest = rest " " unquote(words[j])
                split_all(rest, depth + 1)
                return
            }
            # `gh -R o/r pr merge` runs `gh pr merge`: its flags move behind
            # the subcommand, kept, so a pinned form still sees them.
            # So do flags between `pr` and `merge`: gh reads `gh pr -R o/r merge`
            # the same way. The subcommand words are unquoted, so `gh "pr"
            # merge` reads as what it runs; every other argument stays as
            # written, quotes kept.
            rest = cmd; opts = ""; j = k + 1
            for (sub_n = 0; sub_n < 2 && j <= nw; sub_n++) {
                # `gh api` has no subcommand: its flags stay where they are.
                while (cmd == "gh" && rest != "gh api" && j <= nw && words[j] ~ /^-/) {
                    opts = opts " " words[j]
                    if (words[j] ~ /^(-R|--repo|--hostname)$/ && j < nw) opts = opts " " words[++j]
                    j++
                }
                if (j > nw) break
                w = words[j++]
                if (unquote(w) !~ /[ \t]/) w = unquote(w)
                # gh'"'"'s own alias for `gh pr create`.
                if (cmd == "gh" && sub_n == 1 && w == "new" && rest == "gh pr") w = "create"
                rest = rest " " w
            }
            rest = rest opts
            for (; j <= nw; j++) rest = rest " " words[j]
            # `xargs gh pr` takes its subcommand from stdin, which no reading
            # of the command can see.
            if (via_xargs && cmd == "gh") print "#unknown"
            # A gh group gh does not ship is an alias or an extension, either
            # of which may run `pr merge`; `gh alias` and `gh extension`
            # define them. None can be read here.
            if (cmd == "gh" && rest !~ /^gh( --?[a-z]|$)/ && (rest !~ /^gh (auth|browse|codespace|gist|issue|org|pr|project|release|repo|cache|run|workflow|label|secret|variable|ssh-key|gpg-key|api|search|status|config|completion|help|version|ruleset|attestation|preview|agent-task)( |$)/))
                print "#unknown"
            print (quoted ? "#in " : "") rest
        }
        # Record a heredoc opened at `s[i]` by the statement `owner`; return
        # the index after its delimiter word, which is unquoted as the shell does.
        function heredoc(s, i, n, depth, owner,    j, ds, dw, c, q) {
            j = i + 2; ds = 0
            if (substr(s, j, 1) == "-") { ds = 1; j++ }
            while (substr(s, j, 1) == " " || substr(s, j, 1) == "\t") j++
            dw = ""; q = ""
            for (; j <= n; j++) {
                c = substr(s, j, 1)
                if (q != "") { if (c == q) q = ""; dw = dw c; continue }
                if (c == "\\" && j < n) { dw = dw c substr(s, ++j, 1); continue }
                if (c == "\047" || c == "\"") { q = c; dw = dw c; continue }
                if (c ~ /[ \t\n;&|<>()]/) break
                dw = dw c
            }
            dw = unquote(dw)
            if (dw != "") {
                hdn[depth]++
                delim[depth, hdn[depth]] = dw; dstrip[depth, hdn[depth]] = ds
                downer[depth, hdn[depth]] = owner
            }
            return j
        }
        # Skip the pending heredoc bodies after the newline at `s[i]`, printing
        # each as `#data <owner> <body>`.
        function skip_bodies(s, i, n, depth,    d, e, line, body) {
            for (d = 1; d <= hdn[depth]; d++) {
                body = ""
                while (i < n) {
                    e = index(substr(s, i + 1), "\n")
                    line = e ? substr(s, i + 1, e - 1) : substr(s, i + 1)
                    i = e ? i + e : n
                    if (dstrip[depth, d]) sub(/^\t+/, "", line)
                    if (line == delim[depth, d]) break
                    body = body " " line
                }
                print "#data " downer[depth, d] body
            }
            hdn[depth] = 0
            return i
        }
        # The command word a statement in progress would run, for a heredoc.
        function owner_of(t,    nw, k) {
            nw = words_of(trim(t))
            for (k = 1; k <= nw && unquote(words[k]) ~ /^([A-Za-z_][A-Za-z0-9_]*=|\{|!|if|then|do|while|until)/; k++) ;
            if (k > nw) return "-"
            # `gh` with its subcommand: `gh pr create` reads text, `gh alias set` a program.
            if (base(unquote(words[k])) == "gh" && k < nw) return "gh " tolower(unquote(words[k + 1]))
            return base(unquote(words[k]))
        }
        # Arithmetic: return the index of the `)` closing the `((` at `s[i]`.
        function arith_end(s, i, n,    j, p) {
            p = 0
            for (j = i; j <= n; j++) {
                if (substr(s, j, 1) == "(") p++
                else if (substr(s, j, 1) == ")" && --p == 0) return j
            }
            return n
        }
        function split_all(s, depth,    n, i, c, q, cur, uq, line_shell, j) {
            n = length(s); q = ""; cur = ""; uq = ""; line_shell = 0; hdn[depth] = 0
            for (i = 1; i <= n; i++) {
                c = substr(s, i, 1)
                if (q == "\047") { if (c == q) q = ""; cur = cur (c == "\n" ? " " : c); continue }
                if (q == "$") {
                    if (c == "\\" && i < n) { cur = cur c substr(s, ++i, 1); continue }
                    if (c == "\047") q = ""
                    cur = cur (c == "\n" ? " " : c); continue
                }
                if (q == "\"") {
                    # A line continuation joins, inside quotes as outside.
                    if (c == "\\" && substr(s, i + 1, 1) == "\n") { i++; continue }
                    if (c == "\\" && i < n) { cur = cur c substr(s, ++i, 1); continue }
                    # `"$(cat <<EOF ...)"`: the body is the message, never
                    # quotes. Only inside an open `$(`: a quoted `a << b` is text.
                    if (substr(s, i, 2) == "<<" && substr(s, i, 3) != "<<<" && cur ~ /\$\([^)]*$/) {
                        j = heredoc(s, i, n, depth, owner_of(cur)); cur = cur substr(s, i, j - i); i = j - 1; continue
                    }
                    if (c == "\n" && hdn[depth] > 0) { i = skip_bodies(s, i, n, depth); cur = cur " "; continue }
                    if (c == q) q = ""
                    # Inside an open `$(` a line break ends a statement.
                    cur = cur (c != "\n" ? c : cur ~ /\$\([^)]*$/ ? ";" : " "); continue
                }
                if (c == "\\" && i < n) {
                    if (substr(s, i + 1, 1) == "\n") { i++; continue }
                    cur = cur c substr(s, ++i, 1); uq = uq " "; continue
                }
                if (c == "$" && substr(s, i + 1, 1) == "\047") { q = "$"; cur = cur c "\047"; uq = uq " "; i++; continue }
                if (c == "\047" || c == "\"") { q = c; cur = cur c; uq = uq " "; continue }
                # Arithmetic is one word: `$((1<<1))` and `((a<<2))` open no heredoc.
                if (substr(s, i, 3) == "$((" || (substr(s, i, 2) == "((" && trim(cur) == "")) {
                    j = arith_end(s, i + (c == "$"), n)
                    cur = cur substr(s, i, j - i + 1); uq = uq " "; i = j; continue
                }
                if (c == "#" && (cur == "" || cur ~ /[ \t]$/)) {
                    while (i < n && substr(s, i + 1, 1) != "\n") i++
                    continue
                }
                if (substr(s, i, 2) == "<<" && substr(s, i, 3) != "<<<") {
                    j = heredoc(s, i, n, depth, owner_of(cur)); cur = cur substr(s, i, j - i); i = j - 1; continue
                }
                # `>|`, `>&`, `<&` and `&>` are redirects, not separators.
                if ((c == "|" || c == "&") && cur ~ /[<>]$/ || (c == "&" && substr(s, i + 1, 1) == ">")) {
                    cur = cur c; uq = uq c; continue
                }
                if (c ~ /[;|&()`\n]/) {
                    if (uq ~ /(^|[ \/\\])(sh|bash|dash|zsh|ksh|ash|source|\.)(\.exe)?([ \t]|$)/) line_shell = 1
                    emit(cur, depth); cur = ""; uq = ""
                    if (c == "(" || c == ")") print "#" c
                    if (c == "\n") {
                        # A body a shell may read is commands; any other is data.
                        if (hdn[depth] > 0 && !line_shell) i = skip_bodies(s, i, n, depth)
                        hdn[depth] = 0; line_shell = 0
                    }
                    continue
                }
                cur = cur c; uq = uq c
            }
            emit(cur, depth)
        }
        { s = s (NR > 1 ? "\n" : "") $0 }
        END { split_all(s, 0) }'
}

# The directory the command operates on. The payload's `cwd` is the session's,
# which resets between calls, while every agent command reaches its worktree
# with a leading `cd <dir> &&`. Trusting `cwd` alone made the gate judge the
# main checkout no matter which branch was being shipped.
effective_dir() {
    # The first line only: a `cd` on a later line runs after the first line's
    # statements, so it cannot say where they ran.
    d=$(printf '%s\n' "$1" | head -n 1 | sed -n 's|^[[:space:]]*cd[[:space:]][[:space:]]*"\{0,1\}\([^"[:space:];&|]*\)"\{0,1\}.*|\1|p' | head -n 1)
    d=$(normalize_path "$d")
    if [ -n "$d" ] && [ -d "$d" ]; then
        printf '%s' "$d"
        return 0
    fi
    printf '%s' "$2"
}

# The command with its single leading `cd <dir> &&` removed, trimmed at both
# ends. Everything else is left exactly as written.
#
# The merge and ready statements below are pinned by string equality, and the function
# above says why every agent command carries that prefix: the payload's `cwd`
# is the session's and resets between calls, so the bare form the pin asks for
# would be judged against the main checkout and denied as a merge to main. The
# pinned form was therefore unreachable from the Bash tool in both directions.
# The prefix is read with the pattern `effective_dir` uses, so the directory
# the gate judges and the directory it strips can never disagree.
#
# Exactly one prefix, and only across `&&`. A second `cd`, a `;`, a `||` or any
# trailing statement survives the strip and fails the equality check that
# follows, so nothing beside the first statement can share its authorization.
bare_statement() {
    bare_command=$(printf '%s' "$1" | sed 's/^[[:space:]]*//; s/[[:space:]]*$//')
    bare_rest=$(printf '%s' "$bare_command" |
        sed -n 's|^cd[[:space:]][[:space:]]*"\{0,1\}[^"[:space:];&|]\{1,\}"\{0,1\}[[:space:]]*&&[[:space:]]*||p')
    if [ -n "$bare_rest" ]; then
        printf '%s' "$bare_rest"
        return 0
    fi
    printf '%s' "$bare_command"
}

# Empty when the git dir cannot be resolved, so the caller can fail open
# rather than build a path rooted at `/` and hand back a remedy telling an
# agent to write the marker at the filesystem root.
marker_path() {
    marker_git_dir=$(git -C "$1" rev-parse --absolute-git-dir 2>/dev/null) || return 1
    [ -n "$marker_git_dir" ] || return 1
    printf '%s/%s' "$marker_git_dir" "$2"
}

# The tier declared for worktree `$1`, or nothing when none is declared or the
# declaration is not `$IMPLEMENT_TIER`. The file's contents never leave this
# function: an unrecognised tier is reported as no tier at all, so a corrupt or
# hostile file can neither reach `deny`'s JSON nor widen anything.
declared_tier() {
    tier_file=$(marker_path "$1" "$TIER_FILE_NAME") || return 1
    [ -f "$tier_file" ] || return 1

    tier_branch=$(git -C "$1" rev-parse --abbrev-ref HEAD 2>/dev/null) || return 1
    [ -n "$tier_branch" ] || return 1

    tier_line=$(head -n 1 "$tier_file" 2>/dev/null |
        tr -d '\r' |
        tr '\t' ' ' |
        sed 's/^ *//; s/ *$//; s/  */ /g')

    # Exactly two fields, and the code says so rather than approximating it.
    # One field is the format this file used before it carried a branch, and
    # reading it as a tier would restore the inheritance bug the format exists
    # to close, so it is refused rather than migrated. Three fields is a typo,
    # and it is refused here rather than incidentally by the branch compare
    # below — a later edit that relaxes that compare must not quietly start
    # accepting a shape this comment promises is rejected.
    case "$tier_line" in
        *' '*' '*) return 1 ;;
        *' '*) ;;
        *) return 1 ;;
    esac

    tier_for=${tier_line% *}
    tier=$(printf '%s' "${tier_line##* }" | tr 'A-Z' 'a-z')

    # `rev-parse --abbrev-ref` prints the literal string `HEAD` when the head is
    # detached, and the snippet that *writes* this file uses that same command -
    # so a declaration made while detached records `HEAD`, and comparing it here
    # would then match every future detached checkout in this worktree. That is
    # the inheritance bug the branch field exists to close, wearing a different
    # hat, and it was reproduced against the version of this function that
    # merely claimed detached heads "grant nothing". A detached head names no
    # branch, so it declares nothing.
    [ "$tier_branch" != "HEAD" ] || return 1

    # A declaration belongs to one branch.
    [ "$tier_for" = "$tier_branch" ] || return 1

    [ "$tier" = "$IMPLEMENT_TIER" ] || return 1
    printf '%s' "$tier"
}

# The identity of what a review covered: a hash of this branch's own diff
# against origin/<main>, not the sha of whichever commit happened to carry it.
# Empty when it cannot be computed, and the caller then fails open exactly as it
# did when a `rev-parse` failed.
#
# The change is strictly tightening one case while relaxing another that never
# mattered:
#
#   rebase, amend, reword         same change -> holds  (it used to break)
#   origin/main moves, no rebase  same change -> holds  (the merge base is put)
#   any edit to a tracked file    new change  -> stales, as before
#   upstream edits a file this    new change  -> stales, which the sha form
#     branch also touches                        did NOT catch
#
# The last row is the point. A sha-keyed marker survives a rebase that lands the
# branch on top of someone else's edits to the very files it changes, which is
# the case most deserving of a second look. A diff-keyed one does not.
review_key() {
    # The preconditions are checked first, and the diff is then piped *raw*.
    # Capturing it in $( ) first would strip the trailing newline, so this
    # function and the recording command the denial prints - a plain
    # `git diff ... | git hash-object --stdin` - would hash different bytes and
    # the gate could never be satisfied. Same pipeline on both sides, always.
    git -C "$1" rev-parse --verify --quiet "origin/$MAIN_BRANCH" >/dev/null 2>&1 || return 1
    git -C "$1" merge-base "origin/$MAIN_BRANCH" HEAD >/dev/null 2>&1 || return 1
    git -C "$1" diff "origin/$MAIN_BRANCH...HEAD" 2>/dev/null |
        git -C "$1" hash-object --stdin 2>/dev/null
}

# Deny unless marker `$3` in worktree `$1` records exactly the change `$2`
# being shipped. `$4` states the rule in CLAUDE.md's own words, `$5` says how
# to satisfy it, and the recording line is derived from the marker name — so
# the instruction and the file the gate reads cannot drift apart.
#
# The marker is meant to hold a sha and nothing enforces that: a mistyped
# redirect, an editor appending a line, a half-written file. Its contents are
# reduced to hex and lower-cased before they reach `deny`, which interpolates
# them into a JSON string — an unescaped quote or a raw newline there emits a
# payload the harness cannot parse, and a *lost* deny decision turns the gate
# off rather than tripping it.
require_marker() {
    require_dir=$1
    require_key=$2
    require_name=$3
    require_rule=$4
    require_how=$5

    require_file=$(marker_path "$require_dir" "$require_name") || exit 0
    # `git -C "$require_dir"`, never `git -C .`. The remedy is pasted into a
    # shell whose cwd is the session's — the main checkout — not the worktree
    # being shipped. With `.` the marker lands in the *shared* git dir holding
    # main's HEAD, where a later command resolving to the main checkout would
    # match it, so one paste of the gate's own instruction could switch it off.
    # Every doc on this branch spells the command with the `cd`; the message
    # must not be the one place that drops it.
    require_record="git -C \\\"$require_dir\\\" diff origin/$MAIN_BRANCH...HEAD | git hash-object --stdin > \\\"$require_file\\\""
    if [ "$require_name" = "$IMPLEMENT_MARKER" ]; then
        # The agent never writes this marker, and pr-gate refuses the write;
        # the review-verdict hook records it, and under Codex, which has no
        # such hook, the user does.
        require_record="end the review with \`REVIEW-VERDICT: pass $require_dir <HEAD>\` and the review-verdict hook records it. Codex: ask the user to run, outside the agent: $require_record"
    fi

    if [ ! -f "$require_file" ]; then
        deny "\"CLAUDE.md: $require_rule. \`$require_name\` has not been recorded for this change. $require_how, then record it:\n\n  $require_record\""
    fi

    # Trim only what a file legitimately picks up — a trailing CR, a BOM,
    # surrounding blanks — then require the remainder to be exactly a sha.
    # Stripping every non-hex byte instead would silently accept `<sha> ok`
    # or a sha with a comment beside it, which a verbatim compare rejects.
    require_reviewed=$(head -n 1 "$require_file" 2>/dev/null |
        tr -d '\r' |
        sed 's/^[[:space:]]*//; s/[[:space:]]*$//')
    case "$require_reviewed" in
        '' | *[!0-9a-fA-F]*) require_reviewed="(not a commit id)" ;;
        *)
            [ ${#require_reviewed} -eq ${#require_key} ] ||
                require_reviewed="(not a commit id)"
            ;;
    esac
    require_reviewed=$(printf '%s' "$require_reviewed" | tr 'A-F' 'a-f')

    if [ "$require_reviewed" != "$require_key" ]; then
        deny "\"CLAUDE.md: $require_rule. \`$require_name\` was recorded for change $require_reviewed but this branch's diff is now $require_key, so the newest work is ungraded. A rebase, an amend or a reword does not move this value; an edit to a tracked file does. $require_how, then record it again:\n\n  $require_record\""
    fi
}

# --- worktree-guard ---------------------------------------------------------

# The owner's private files in the repository root: his broker login and his
# real trading setup. No edit tool and no shell command opens them.
PRIVATE_FILES='cedro[.]txt|quantick-real[.]toml'

# True when directory `$1` is in the primary worktree of the repository this
# script belongs to, whatever that has checked out. Every linked worktree has
# a git dir of its own.
in_main_checkout() {
    main_git_dir=$(git -C "$(dirname "$0")" rev-parse --path-format=absolute --git-common-dir 2>/dev/null) || return 1
    dir_git_dir=$(git -C "$1" rev-parse --absolute-git-dir 2>/dev/null) || return 1
    [ "$dir_git_dir" -ef "$main_git_dir" ]
}

# True when `$1`, whose nearest existing directory is `$2`, is the owner's own
# material rather than source: ignored, there but untracked, or new in a
# folder git tracks nothing of (a new folder of `docs/` included).
untracked_path() {
    if [ -e "$1" ]; then
        [ -z "$(git -C "$2" ls-files -- ":(icase)$(basename "$1")")" ]
        return
    fi
    git -C "$2" check-ignore -q -- "$1" && return 0
    [ -n "$(git -C "$2" ls-files -- . | head -n 1)" ] || return 0
    [ "$(git -C "$2" rev-parse --show-prefix)" = docs/ ] && [ ! -d "$(dirname "$1")" ]
}

worktree_guard() {
    paths=$(edit_paths)
    [ -n "$paths" ] || exit 0
    printf '%s\n' "$paths" | grep -qiE "(^|[\\/])($PRIVATE_FILES)[. ]*\$" &&
        deny '"This is a private file of the owner. Ask him to change it himself."'

    # An explicit opt-out for the rare deliberate edit on the main checkout: a
    # hotfix, a repo-hygiene sweep. Set it in the shell before launching.
    [ "${QUANTICK_ALLOW_MAIN_WRITES:-}" != 1 ] || exit 0

    old_ifs=$IFS
    IFS='
'
    for raw in $paths; do
        path=$(absolute_edit_path "$raw")

        # The live goal is agent working state and is deliberately written
        # before the branch artifact exists. Tracked skills and hooks are not
        # exempt: they belong in the worktree like every other repository edit.
        case "$path" in
            */.claude/GOAL.md) continue ;;
        esac

        dir=$(nearest_existing_dir "$path") || continue
        if in_main_checkout "$dir"; then
            untracked_path "$path" "$dir" && continue
        else
            # Another repository's primary worktree is guarded on `main` only.
            git_dir=$(git -C "$dir" rev-parse --absolute-git-dir 2>/dev/null) || continue
            common_dir=$(git -C "$dir" rev-parse --path-format=absolute --git-common-dir 2>/dev/null) || continue
            [ "$git_dir" = "$common_dir" ] || continue
            [ "$(git -C "$dir" rev-parse --abbrev-ref HEAD 2>/dev/null)" = "$MAIN_BRANCH" ] || continue
        fi

        deny "\"CLAUDE.md: one goal, one worktree. This write lands in the main checkout. Create the worktree first:\n\n  git fetch origin\n  git worktree add -b <prefix>/<slug> ../quantick-worktrees/<prefix>-<slug> origin/$MAIN_BRANCH\n\nthen work inside that directory. Set QUANTICK_ALLOW_MAIN_WRITES=1 to override deliberately.\""
    done
    IFS=$old_ifs
    exit 0
}

# --- destructive commands ---------------------------------------------------

# PowerShell command `$1` as lower-case text, one line per rough statement:
# split on `;`, `|`, `&` and line breaks outside quotes and here-strings, with
# comments, quotes and backticks dropped. Not a parser: the rules that read it look
# anywhere in a line and deny when unsure.
powershell_text() {
    printf '%s\n' "$1" | awk '
        { s = s $0 "\n" }
        END {
            s = tolower(s); gsub(/`\n/, " ", s); gsub(/`["\047]?/, "", s); n = length(s); q = ""
            for (i = 1; i <= n; i++) {
                c = substr(s, i, 1); two = substr(s, i, 2)
                if (q == "" && (two == "@\047" || two == "@\"")) { q = substr(s, ++i, 1) "@"; continue }
                if (length(q) == 2) { if (two == q) { q = ""; i++ } else out = out (c ~ /[;|&\n"\047]/ ? " " : c); continue }
                if (q == "" && (c == "\047" || c == "\"")) { q = c; continue }
                if (c == q) { q = ""; continue }
                if (q == "" && c == "#" && (i == 1 || substr(s, i - 1, 1) ~ /[ \t\n;]/)) {
                    while (i < n && substr(s, i + 1, 1) != "\n") i++
                    continue
                }
                if (c ~ /[;|&\n]/) c = q == "" ? "\n" : " "
                else if (c ~ /[(){}]/) c = " " c " "
                else if (c == ",") c = " "
                out = out c
            }
            print out
        }'
}

# True when PowerShell text `$1` spells a git or gh command some rule of this
# gate judges. Only the Bash reader can tell the allowed forms apart, so the
# caller sends every one of them there.
powershell_gated() {
    printf '%s\n' "$1" | awk '
        BEGIN { opts = "(\\.exe)?( +-[^ ]+( +[^- ][^ ]*)*)* +" }
        /code-review-ok/ { hit = 1 }
        $0 ~ "(^|[^a-z0-9_-])git" opts "push( |$)" { hit = 1 }
        $0 ~ "(^|[^a-z0-9_-])git" opts "commit( |$)" { commit = 1; if (/ -[acefmqsv]*n[acefmqsv]*( |$)/) hit = 1 }
        /--no-veri/ { skip = 1 }
        $0 ~ "(^|[^a-z0-9_-])git" opts "reset .*--ha" { hit = 1 }
        $0 ~ "(^|[^a-z0-9_-])git" opts "clean .*-[a-z-]*f" { hit = 1 }
        $0 ~ "(^|[^a-z0-9_-])git" opts "(checkout|restore)( .*)? (\\./?|:/|\\*)( |$)" { hit = 1 }
        $0 ~ "(^|[^a-z0-9_-])gh" opts "pr" opts "(merge|ready|create|new)( |$)" { hit = 1 }
        $0 ~ "(^|[^a-z0-9_-])gh" opts "api .*(merge( |$)|graphql|draft| -x| -f|--method|--field|--raw-field|--input)" { hit = 1 }
        END { exit !(hit || (commit && skip)) }'
}

# Reads statements, one per line, and prints `kill` when they stop a process
# picked by the app's name or folder and `private` when they open one of the
# owner's private files. Naming a private file is fine in a git or gh message,
# a search exclusion, an existence test, or as QUANTICK_CONFIG for a launch.
owner_harm() {
    awk -v private="$PRIVATE_FILES|(cedro|quantick-real)([.][a-z]*)?[*?[]" '
        # `l` without its quoted spans that hold a space: message text.
        function without_text(l,    out, w) {
            gsub(/\\./, "", l); out = ""
            while (match(l, /"[^"]*"|\047[^\047]*\047/)) {
                w = substr(l, RSTART, RLENGTH)
                out = out substr(l, 1, RSTART - 1) (w ~ / / ? "" : w)
                l = substr(l, RSTART + RLENGTH)
            }
            return out l
        }
        {
            l = tolower($0); sub(/^#in /, "", l)
            if (l ~ /^#data (cat|tee|git|gh|-)( |$)/ || (l ~ /^#/ && l !~ /^#(data|assign) /)) next
            text = l ~ /^(git|gh)( |$)/
            if (text) { l = without_text(l); gsub(/ (--grep=|-[sg])[^ ]+/, "", l) }
            gsub(/["\047]/, "", l); gsub(/,/, " ", l)

            p = l
            if (gsub(/quantick_config[ )]*[= ] *[^ ]*/, "", p) && l ~ private) config = 1
            if (config && p ~ /\$[ {]*(env:)?quantick_config/) print "private"
            gsub(/(--exclude[= ]|!)[^ ]*/, "", p)
            if (p ~ /^ *(\$[a-z_]+ *= *)?(echo|printf|write-output|write-host|ls|dir|stat|test|\[\[?|test-path|get-childitem|gci|get-item)( |$)/) p = index(p, ">") ? substr(p, index(p, ">")) : ""
            if (p ~ private) print "private"

            if (text || l ~ /^ *(#|(echo|printf|rg|sed|cat|head|tail|cargo|write-output|write-host)( |$))/) next
            # grep and awk pick a process only out of a process list.
            filter = l ~ /^ *(grep|findstr|select-string|sls|awk)(\.exe)? /
            lists = filter ? listed : carry || l ~ /(^|[ \/\\])(get-process|gps|ps|pgrep|pidof|tasklist)(\.exe)?( |$)|getprocess|win32_process|-(like|match|eq|name) |name=|\.(startswith|contains) *\(/
            if (lists) listed = 1
            # PowerShell breaks after `(`: the argument is on the next line.
            carry = lists && l ~ /\( *$/
            kills = !filter && (l ~ /(^|[ \/\\])(stop-process|spps|kill|taskkill|pkill|killall|tskill)(\.exe)?( |$)/ || l ~ /\.(kill|closemainwindow|terminate) *\(/ || l ~ /(wmic|cimmethod|ciminstance).*(terminate|delete)|remove-ciminstance/)
            # A path naming the project folder is the app only where processes
            # are picked by path; elsewhere it may hold a pid file.
            if (!lists && l !~ /pkill/) gsub(/quantick[^ \/\\]*[\/\\]/, "", l)
            app = l ~ /quantick/ || (kills && l ~ /(^| )(q|qu|qua|quan|quant|quanti|quantic)[*]?( |$)/)
            by_id = l ~ /(^| )[0-9][0-9]+( |$)/ && l !~ /\$/
            if (kills && (app || (picked && !by_id) || l ~ /(-name|\/im) +\$/)) print "kill"
            if (kills && !by_id && l ~ /(\$|\(|(^|[ \/\\])kill( -[^ ]+)*) *$/) open = 1
            if (lists && app) { picked = 1; if (open) print "kill" }
        }'
}

# Deny a push that rewrites or writes `main`, a commit past its hooks, a
# command that throws away the main checkout's changes, stopping the owner's
# app by name, and opening his private files. `$1` is what `shell_statements`
# or `powershell_text` read in the command.
deny_destructive() {
    judged=$1
    # What PowerShell runs in brackets is a statement of its own here.
    [ "$(json_string_field tool_name)" != PowerShell ] || judged=$(printf '%s\n' "$1" | sed 's/[(){}]/&\n/g')
    case "$(printf '%s\n' "$judged" | owner_harm)" in
        *private*) deny '"This names a private file of the owner, which no command opens. Search for the name with the Grep tool; ask him for anything the file holds."' ;;
        *kill*) deny '"This could stop the app the owner is trading in. Stop only a process you started, alone, by its number: `Stop-Process -Id <pid>` or `kill <pid>`."' ;;
    esac
    [ "$(json_string_field tool_name)" != PowerShell ] || return 0

    here=$(normalize_path "$(json_string_field cwd)")
    outer=
    while IFS= read -r line; do
        case "$line" in
            '#cd '* | '#push '* | '#discard '*)
                to=$(normalize_path "${line#* }")
                case "$to" in
                    /* | ?:/*) ;;
                    '~'*) to="$HOME${to#?}" ;;
                    *) to="$here/$to" ;;
                esac
                # A directory this cannot read is judged as the one before it.
                [ -d "$to" ] || to=$here
                ;;
        esac
        case "$line" in
            '#cd '*) here=$to ;;
            '#(') outer="$here
$outer" ;;
            '#)') [ -z "$outer" ] || { here=${outer%%"
"*}; outer=${outer#*"
"}; } ;;
            '#force') deny '"No force-push: add a new commit on top, or push the work to a new branch."' ;;
            '#push '*)
                case "$(git -C "$to" symbolic-ref --quiet --short HEAD 2>/dev/null) $(git -C "$to" rev-parse --abbrev-ref '@{push}' 2>/dev/null)" in
                    "$MAIN_BRANCH "* | *"/$MAIN_BRANCH") line='#push-main' ;;
                esac
                ;;
            '#no-verify') deny '"No commit past its hooks: run it without `--no-verify` or `-n` and fix what the hook reports."' ;;
            '#discard '*)
                in_main_checkout "$to" &&
                    deny '"This throws away changes in the main checkout, where the owner keeps his files. Run it in your own worktree, as `git -C <worktree path> ...` with the path written out."'
                ;;
        esac
        [ "$line" != '#push-main' ] ||
            deny "\"Nobody pushes to \`$MAIN_BRANCH\`: push your task branch by name, \`git push -u origin <prefix>/<slug>\`, and open a PR.\""
    done <<EOF
$1
EOF
}

# --- pr-gate ----------------------------------------------------------------

# The statement among `shell_statements` output `$1` that runs `$2`, or
# nothing. A flag the gate reads must come from the statement it matched
# rather than from anywhere else on the line: a `--draft` in a neighbouring
# `echo` is not a draft PR.
gh_statement() {
    printf '%s\n' "$1" |
        grep -E "^$2([[:space:]]|$)" |
        head -n 1
}

# True when statements `$1` run `$2`.
has_statement() {
    printf '%s\n' "$1" | grep -qE "^$2([[:space:]]|\$)"
}

# True when statements `$1` write the review marker, as `shell_statements`
# judged it. Reading or removing it stays allowed; removing only makes the
# gate stricter.
writes_marker() {
    printf '%s\n' "$1" | grep -qx '#writes-marker'
}

# True when statements `$1`, outside those already judged and outside `git`
# statements and the heredocs `git` or `gh pr|issue|release|gist` read as
# text (a commit message, a PR body; `gh alias` and `gh extension` input may
# be a program and is rescanned), still spell a gated call or a marker write
# once flattened. See its use in `pr_gate`.
unknown_gated() {
    # `#unknown`: the splitter met a `gh` whose subcommand comes from stdin.
    printf '%s\n' "$1" | grep -qx '#unknown' && return 0
    printf '%s\n' "$1" |
        grep -vE '^(git( |$)|#data (git|gh (pr|issue|release|gist)) |#(writes-marker$|assign |in )|gh pr (merge|ready|create)( |$)|gh api( |$))' |
        tr -d "'\"\\\\\$\`{}," | tr 'A-Z\t' 'a-z ' |
        sed 's/[0-9]*>>* *\/dev\/null//g; s/[0-9]*>&[0-9]//g' |
        grep -qE 'gh +pr +(merge|ready|create|new)|gh +api.*(/merge|graphql|draft)|code-review-ok.*(>|(^| )(tee|cp|mv|install|ln|touch|dd|truncate|rsync|curl|wget|sort|tar|unzip|cpio|python3?|py|perl|ruby|node|pwsh|powershell|cmd|exec)( |$)|sed .*-i)|((>|(^| )(tee|cp|mv|install|ln|touch|dd|truncate|rsync|curl|wget|sort|tar|unzip|cpio|python3?|py|perl|ruby|node|pwsh|powershell|cmd|exec) ).*code-review-ok)'
}

# True when a `gh api` statement in `$1` merges, enqueues or un-drafts a PR: a
# PUT to REST `pulls/<n>/merge`; a `draft=` field, or a PATCH with `--input`,
# on `pulls/<n>`; or a GraphQL call (`graphql`, `/graphql` or a URL) naming
# the merge, auto-merge, enqueue or ready mutations, or taking its query from
# a file or an expansion the gate cannot read. Matched with quotes removed, so
# `merge''PullRequest` is the mutation it spells. Reads stay ungated.
api_ships_pr() {
    printf '%s\n' "$1" | awk '
        /^gh api([ \t]|$)/ {
            s = tolower($0); gsub(/["\047\\]/, "", s)
            if (s ~ /[ \t](https?:\/\/[^ \t]*)?\/?graphql([ \t?]|$)/ && s ~ /mergepullrequest|enablepullrequestautomerge|enqueuepullrequest|markpullrequestreadyforreview|mergebranch|updaterefs?[^a-z]|deleteref|createcommitonbranch|--input|query=@|\$/) hit = 1
            pull = s ~ /pulls\/[^\/ \t"\047?]+([ \t"\047?]|$)/
            if (s ~ /pulls\/[^\/ \t]+\/merge/ && s ~ /(-x|--method)[= ]?["\047]?put/) hit = 1
            if (pull && s ~ /(-f|--field|--raw-field)[= ]?["\047]?draft=/) hit = 1
            if (pull && s ~ /--input/ && s ~ /(-x|--method)[= ]?["\047]?patch/) hit = 1
            # Moving a branch ref, merging branches server-side or committing
            # a file through the API ships code past every PR check: any write
            # to `git/refs`, `merges` or `contents/`.
            if (s ~ /(git\/refs|\/merges)([\/ \t?]|$)|\/contents\// && s ~ /(-x|--method)[= ]?(post|put|patch|delete)|(^| )(-f|--field|--raw-field|--input)( |=|$)/) hit = 1
        }
        END { exit !hit }'
}

# The statement with its quoted spans blanked out, so a flag can be read from
# what the command *does* rather than from what a title or a body says.
#
# This exists because the first version of the draft exemption globbed the
# whole statement, and `gh pr create --title "Make --draft PRs ungated"` then
# opened a real, un-reviewed PR. The file already carries that lesson one
# function up: `runs_command` splits into statements precisely so a commit
# message naming a gated command cannot trip the gate. Reading a *flag* needs
# the same care, and more of it — there the mistake blocks something that
# should pass, here it passes something that should be blocked.
#
# A title with a space in it has to be quoted, so blanking quoted spans covers
# the reachable spellings. It is deliberately not a shell parser: what it
# cannot understand it leaves in place, and anything left in place is read as
# an argument, which errs towards gating.
unquoted_arguments() {
    printf '%s' "$1" | sed 's/"[^"]*"/ /g; s/'"'"'[^'"'"']*'"'"'/ /g'
}

# True when the statement asks for a draft PR, as a whole argument word.
#
# Every uncertainty here resolves to *not a draft*, because the two mistakes
# are not the same size: reading a draft as a real PR costs a permission
# prompt, while reading a real PR as a draft opens it with no review at all.
draft_flag() {
    # An odd count of either quote character means a span this cannot pair
    # off, so `unquoted_arguments` cannot be trusted to have blanked the right
    # text. Refuse rather than guess.
    for draft_quote in '"' "'"; do
        draft_quotes=$(printf '%s' "$1" | tr -cd "$draft_quote" | wc -c)
        [ $((draft_quotes % 2)) -eq 0 ] || return 1
    done

    draft_words=$(unquoted_arguments "$1")

    # `--draft=<value>` is a draft only when gh would read the value as true.
    # gh parses it with Go's ParseBool, whose true spellings are exactly these
    # six — so `--draft=f`, `--draft=F` and `--draft=False` are all *false*,
    # and a gate that reads them as a draft opens a real, un-reviewed PR. Only
    # `false` and `0` were excluded before, which left the other four spellings
    # of the same instruction wide open. `-d=<value>` is the same flag, and gh
    # keeps the last value given, so `--draft -d=false` is not a draft.
    printf '%s\n' "$draft_words" | tr -s ' \t' '\n\n' | awk '
        /^(--draft|-d)$/ { draft = 1; next }
        /^(--draft|-d)=/ { v = $0; sub(/^[^=]*=/, "", v); draft = (v ~ /^(1|t|T|true|TRUE|True)$/) }
        END { exit !draft }'
}

# The PR number the statement names, or nothing.
#
# A *whole word* of digits, never a digit run pulled out of one: splitting on
# every non-digit read `--body-file notes2.md 42` as PR 2. And exactly one such
# word, or none — two bare numbers mean the operand cannot be told from a
# flag's value, and a gate that counts the wrong PR's threads is worse than one
# that counts none, because it reports a clean number for a branch nobody
# reviewed. The caller turns "none" into a question rather than a pass.
pr_number() {
    number_words=$(unquoted_arguments "$1" | tr -s ' \t' '\n\n' | grep -E '^[0-9]+$')
    [ "$(printf '%s\n' "$number_words" | grep -c '[0-9]')" -eq 1 ] || return 0
    printf '%s' "$number_words"
}

# The PR number of the one merge an agent may run into `main`, or failure:
# `gh pr merge <n> --auto --squash|--merge --match-head-commit <HEAD>`, flags
# in any order, the sha literal (quotes allowed) and equal to `$2`. Behind one
# `cd <dir> &&` (see `bare_statement`) and before a trailing `2>&1` or
# `| tail [-n] [-N]`, which only trim output. Any other character - `$`,
# `(`, `;`, `&`, `|`, a newline, a `/` of `--repo o/r` - or any other word,
# `--admin` and `--no-verify` among them, is refused.
pinned_auto_merge() {
    [ -n "$2" ] || return 1
    pin=$(bare_statement "$1" |
        sed 's/[[:space:]]*\(2>&1[[:space:]]*\)\{0,1\}|[[:space:]]*tail\([[:space:]]\{1,\}-n\{0,1\}[[:space:]]*-\{0,1\}[0-9]\{1,\}\)\{0,1\}[[:space:]]*$//; s/[[:space:]]\{1,\}2>&1[[:space:]]*$//')
    case "$pin" in
        '' | *[!A-Za-z0-9\ \'\"-]*) return 1 ;;
    esac
    printf '%s\n' "$pin" | tr -d "'\"" | awk -v head="$2" '
        $1 != "gh" || $2 != "pr" || $3 != "merge" || $4 !~ /^[0-9]+$/ { exit 1 }
        {
            for (i = 5; i <= NF; i++) {
                if ($i == "--auto") auto++
                else if ($i == "--squash" || $i == "--merge") how++
                else if ($i == "--match-head-commit" && i < NF) { pins++; sha = tolower($(++i)) }
                else exit 1
            }
            if (auto != 1 || how != 1 || pins != 1 || sha != tolower(head)) exit 1
            print $4
        }'
}

# The longest the deep check may run. The harness lets a command through when
# a hook outlives its settings timeout (60 s), so the gate keeps a shorter
# deadline of its own and refuses at it. QUANTICK_GATE_DEADLINE may set it
# from 1 to 50 s, always inside the harness timeout.
GATE_DEADLINE_SECONDS=7

pr_gate() {
    gate_raw=$(json_string_field command)
    # Every shell call passes here, and each spawn costs tens of milliseconds on
    # Windows. Only a command naming `gh` (or `gh.exe`, or `gh` and a JSON
    # `\t`) before `pr` or `api`, the review marker, or a word of a destructive
    # command reaches the deep check.
    case "$gate_raw" in
        *[gG][hH][[:space:].\\]*[pP][rR]* | *[gG][hH][[:space:].\\]*[aA][pP][iI]* | \
            *[cC][oO][dD][eE]-[rR][eE][vV][iI][eE][wW]-[oO][kK]* | \
            *[gG][iI][tT]*push* | *[gG][iI][tT]*commit*-*n* | *[gG][iI][tT]*reset*--ha* | *[gG][iI][tT]*clean*-*f* | \
            *[gG][iI][tT]*checkout*[.*/]* | *[gG][iI][tT]*restore*[.*/]* | \
            *[kK][iI][lL][lL]* | *[sS][tT][oO][pP]-[pP]* | *[sS][pP][pP][sS]* | *[tT][eE][rR][mM][iI][nN][aA][tT][eE]* | \
            *[cC][lL][oO][sS][eE][mM][aA][iI][nN]* | *[wW][mM][iI][cC]* | \
            *[cC][eE][dD][rR][oO][.*?[]* | *[qQ][uU][aA][nN][tT][iI][cC][kK]-[rR][eE][aA][lL]*) ;;
        *) exit 0 ;;
    esac
    gate_deadline=$GATE_DEADLINE_SECONDS
    case "${QUANTICK_GATE_DEADLINE:-}" in [1-9] | [1-4][0-9] | 50) gate_deadline=$QUANTICK_GATE_DEADLINE ;; esac
    command -v timeout >/dev/null 2>&1 || pr_gate_deep
    # A file, not `$( )`: a `gh` the timeout orphans would hold a pipe open.
    gate_out=$(mktemp) || pr_gate_deep
    printf '%s' "$input" | timeout "$gate_deadline" sh "$0" pr-gate-deep > "$gate_out"
    gate_status=$?
    gate_decision=$(cat "$gate_out")
    rm -f "$gate_out"
    case "$gate_status" in
        124 | 137) deny "\"pr-gate did not finish its check within $gate_deadline s, so the command is refused rather than let through. Retry it.\"" ;;
    esac
    [ -z "$gate_decision" ] || printf '%s\n' "$gate_decision"
    exit 0
}

pr_gate_deep() {
    command=$(json_command "$(json_string_field command)")
    if [ "$(json_string_field tool_name)" = PowerShell ]; then
        gate_lines=$(powershell_text "$command")
        deny_destructive "$gate_lines"
        powershell_gated "$gate_lines" &&
            deny '"Guarded git and gh commands run through the Bash tool, where this gate can read them: `cd <worktree> && <command>`."'
        exit 0
    fi
    gate_lines=$(shell_statements "$command")
    deny_destructive "$gate_lines"

    # The review's record is written by the review-verdict hook, or under
    # Codex by the user; an agent writing it would be grading its own work.
    writes_marker "$gate_lines" &&
        deny "\"\`$IMPLEMENT_MARKER\` records an independent review: the review-verdict hook writes it from the reviewer's verdict line, and under Codex the user runs the recording command outside the agent. An agent never writes it.\""

    # `gh api` reaches the endpoints behind `gh pr merge` and `gh pr ready`
    # with none of the flags this gate reads, so it never carries them.
    api_ships_pr "$gate_lines" &&
        deny '"`gh api` does not merge, enqueue or un-draft a PR past this gate; use `gh pr merge` or `gh pr ready <number>`, which it checks."'

    # Recognition is not proof. Text the splitter did not read as a gated
    # statement, flattened (quotes, escapes, `$`, braces and commas removed,
    # lower-cased), still spelling a gated call or a marker write means the
    # gate cannot tell what runs, and unknown is not a pass: ask. Statements
    # it already judged, and `git` statements with their heredocs, whose text
    # is a commit message, are not rescanned. Beside a recognised gated
    # statement it is a refusal, since the two cannot share one check.
    gate_unknown=
    unknown_gated "$gate_lines" && gate_unknown=1

    # Tested most-restrictive first, and that order is the rule: `gh pr create
    # --draft && gh pr ready` must be judged as the ready, not as a draft.
    if has_statement "$gate_lines" "gh pr merge"; then
        gate_action=merge
    elif has_statement "$gate_lines" "gh pr ready"; then
        gate_action=ready
    elif has_statement "$gate_lines" "gh pr create"; then
        gate_action=create
    elif [ -n "$gate_unknown" ]; then
        ask "\"pr-gate cannot tell whether this command runs \`gh pr merge|ready|create\`, a \`gh api\` merge or un-draft, or writes \`$IMPLEMENT_MARKER\`. Run a gated command as its own plain statement; approve only if the text merely mentions one.\""
    else
        exit 0
    fi
    [ -z "$gate_unknown" ] ||
        deny '"Run the gated command alone: something beside it spells another gated call or a marker write the gate cannot read, and the two cannot share one check."'

    dir=$(effective_dir "$command" "$(normalize_path "$(json_string_field cwd)")")
    [ -d "$dir" ] || exit 0
    gate_head=$(git -C "$dir" rev-parse HEAD 2>/dev/null)

    # No agent merges to `main` by hand: after handoff it enables auto-merge
    # pinned to the reviewed HEAD, and GitHub merges once `ci-ok` passes.
    # Refused before any marker read or network call.
    if [ "$gate_action" = merge ]; then
        gate_pr=$(pinned_auto_merge "$command" "$gate_head") ||
            deny '"No agent merges to main by hand. After handoff enable auto-merge alone, as `gh pr merge <number> --auto --merge|--squash --match-head-commit <reviewed HEAD>` with the sha written out; no immediate merge, --admin, --no-verify, alternate repository or chained command."'
    fi

    key=$(review_key "$dir")
    # No origin/<main> or an unrelated history: key on the commit, stricter
    # than failing open.
    [ -n "$key" ] || key=$gate_head
    [ -n "$key" ] || exit 0

    # An `implement` branch owes its one code-review before any PR opens,
    # draft included, and then goes ready on it alone. Any other branch opens
    # a draft freely: a draft ships nothing.
    if [ "$(declared_tier "$dir")" = "$IMPLEMENT_TIER" ]; then
        require_marker "$dir" "$key" "$IMPLEMENT_MARKER" \
            "an implement branch opens its PR only after code-review" \
            "Run the code-review skill over \`git diff origin/$MAIN_BRANCH...HEAD\` and fix its valid findings"
        [ "$gate_action" = merge ] || exit 0
    else
        [ "$gate_action" = create ] && draft_flag "$(gh_statement "$gate_lines" "gh pr create")" && exit 0
        require_marker "$dir" "$key" "$IMPLEMENT_MARKER" \
            "no branch ships without a code-review" \
            "Run the code-review skill over \`git diff origin/$MAIN_BRANCH...HEAD\` and fix its valid findings"
        [ "$gate_action" = create ] && exit 0
    fi

    # The ruleset's required `ci-ok` holds the auto-merge until full CI is
    # green, so the merge owes only its own PR's identity here.
    if [ "$gate_action" = merge ]; then
        gate_identity=$(cd "$dir" && gh pr view "$gate_pr" --json baseRefName,headRefName,headRefOid,state,isDraft,isCrossRepository \
            --jq '[.baseRefName,.headRefName,.headRefOid,.state,(.isDraft|tostring),(.isCrossRepository|tostring)] | join(" ")' 2>/dev/null)
        [ "$gate_identity" = "$MAIN_BRANCH $(git -C "$dir" symbolic-ref --quiet --short HEAD 2>/dev/null) $gate_head OPEN false false" ] ||
            deny '"Auto-merge names the open, non-draft PR from this branch into main, its head at this reviewed HEAD, after a fetch."'
        exit 0
    fi

    gate_pr=$(pr_number "$(gh_statement "$gate_lines" "gh pr ready")")
    [ -n "$gate_pr" ] || deny '"Name the PR number explicitly."'

    # Draft pushes run only `gate`, so readiness is where full CI is owed:
    # every FULL_CI_CHECKS verdict at the exact reviewed HEAD (or, for a
    # prose-only head, `gate` with its `rust-skip`), read from the sibling
    # script that owns the list.
    full_ci_script="$(dirname "$0")/full_ci.sh"
    [ -f "$full_ci_script" ] ||
        ask '"Full CI at the exact head cannot be verified because full_ci.sh is not beside the gate."'
    full_ci_reason=$(sh "$full_ci_script" verify "$dir" 2>&1 >/dev/null)
    full_ci_status=$?
    if [ "$full_ci_status" -eq 2 ]; then
        ask "\"Full CI at the exact head could not be read from GitHub; unknown is not green. $full_ci_reason\""
    elif [ "$full_ci_status" -ne 0 ]; then
        deny "\"Full final-head CI gates \`gh pr ready\`: $full_ci_reason Run full CI on this head with \`gh pr edit $gate_pr --add-label full-ci\`, wait for every full-CI job to pass, then retry.\""
    fi
    exit 0
}

# --- review-verdict ---------------------------------------------------------

# A background code-review hands its report back through SubagentHandback; a
# foreground fork ends on it as the subagent's last message. The main agent's
# own text is never read; a subagent could still write the line, so this is
# workflow evidence like every marker, not a boundary. The report's last
# `REVIEW-VERDICT: pass|fail <worktree> <reviewed HEAD>` counts only while that
# worktree sits at that HEAD, whatever its tier, since pr-gate asks every
# branch for the marker: `pass` writes
# `review_key`, the value pr-gate compares, so a later commit leaves it stale;
# `fail` removes the record. Anything else changes nothing.
review_verdict() {
    verdict_flat=$(printf '%s' "$input" | tr -d '\r\n')
    if [ "$(json_string_field hook_event_name)" = SubagentStop ]; then
        verdict_report=${verdict_flat#*\"last_assistant_message\"}
    elif [ "$(json_string_field tool_name)" = SubagentHandback ]; then
        verdict_report=${verdict_flat#*\"tool_input\"}
    else
        exit 0
    fi
    [ "$verdict_report" != "$verdict_flat" ] || exit 0

    # JSON spells C:\src\x as C:\\src\\x: one slash first, so a path segment
    # starting with n never reads as a \n line break.
    verdict=$(printf '%s' "$verdict_report" |
        sed 's/\\\\/\//g; s/\\[nrt]/\n/g' |
        sed -n 's/^.*REVIEW-VERDICT:[[:space:]*_]*\(pass\|fail\)[*_]*[[:space:]]\{1,\}["`]*\([^"`[:space:]]\{1,\}\)["`]*[[:space:]]\{1,\}\([0-9a-fA-F]\{7,40\}\).*$/\1 \2 \3/p' |
        tail -n 1)
    [ -n "$verdict" ] || exit 0
    set -f
    # shellcheck disable=SC2086 # three words, none of them globbed
    set -- $verdict
    set +f
    verdict_reviewed=$(printf '%s' "$3" | tr 'A-F' 'a-f')
    dir=$2
    [ -d "$dir" ] || exit 0
    case "$(git -C "$dir" rev-parse HEAD 2>/dev/null)" in
        "$verdict_reviewed"*) ;;
        *) exit 0 ;;
    esac
    verdict_file=$(marker_path "$dir" "$IMPLEMENT_MARKER") || exit 0
    if [ "$1" = fail ]; then
        rm -f "$verdict_file"
        exit 0
    fi
    verdict_key=$(review_key "$dir")
    [ -n "$verdict_key" ] || exit 0
    printf '%s\n' "$verdict_key" > "$verdict_file"
    exit 0
}

case "$mode" in
    worktree-guard) worktree_guard ;;
    pr-gate) pr_gate ;;
    pr-gate-deep) pr_gate_deep ;;
    review-verdict) review_verdict ;;
    *) exit 0 ;;
esac
