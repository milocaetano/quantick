#!/bin/sh
# Agent guardrails for quantick. See .claude/hooks/README.md.
#
#   worktree-guard    PreToolUse on Edit|Write|NotebookEdit. Denies a write
#                     to tracked source in the main checkout, whatever it has
#                     checked out ("one goal, one worktree"), and any write to
#                     the owner's private files.
#   pr-gate           PreToolUse on Bash|PowerShell. Denies destructive
#                     commands (see `deny_owner_harm` and `deny_git_harm`), a
#                     `gh api` merge or un-draft, and every `gh pr merge` but
#                     head-pinned auto-merge into main; `ci-ok` holds that
#                     until CI is green. `gh pr ready` names its PR and,
#                     outside an `implement` branch, wants full CI (every job
#                     in FULL_CI_CHECKS) green at the exact HEAD, read by the
#                     sibling `full_ci.sh`. Fails closed at its own deadline.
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
# cut from.
MAIN_BRANCH="main"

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
# Beside the statements it prints what `deny_git_harm` judges: `#cd <dir>`,
# `#(` and `#)` to follow the working directory, and what `judge_git` finds.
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
        function is_redirect(w) { return w ~ /^[0-9]*(&?>>?|>[|&]|<&?|<>|&>>?)/ }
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
        function emit(t, depth,    nw, k, w, b, o, cmd, j, rest, opts, sub_n, via_xargs) {
            t = trim(t)
            if (t == "") return
            if (depth < 8) judge_quoted(t, depth)
            nw = words_of(t)
            k = 1; via_xargs = 0
            while (k <= nw) {
                w = unquote(words[k]); b = base(w)
                if (w ~ /^(\{|!|if|then|else|elif|do|while|until|coproc)$/) { k++; continue }
                if (w == "function") { k += 2; continue }
                if (is_redirect(words[k])) {
                    k += (words[k] ~ /[<>&]$/) ? 2 : 1
                    continue
                }
                if (w ~ /^[A-Za-z_][A-Za-z0-9_]*=/) { k++; continue }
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
            # Nothing but assignments: the statement itself, as written.
            if (k > nw) { print (quoted ? "#in " : "") t; return }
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
                    if (c == "\n" && hdn[depth] > 0) { i = skip_bodies(s, i, n, depth); cur = cur ";"; continue }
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

# The tier declared for worktree `$1`, or nothing when none is declared or the
# declaration is not `$IMPLEMENT_TIER`. The file's contents never leave this
# function: an unrecognised tier is reported as no tier at all, so a corrupt or
# hostile file can neither reach `deny`'s JSON nor widen anything.
declared_tier() {
    tier_git_dir=$(git -C "$1" rev-parse --absolute-git-dir 2>/dev/null) || return 1
    tier_file=$tier_git_dir/$TIER_FILE_NAME
    [ -f "$tier_file" ] || return 1

    tier_branch=$(git -C "$1" rev-parse --abbrev-ref HEAD 2>/dev/null) || return 1
    [ -n "$tier_branch" ] || return 1

    tier_line=$(head -n 1 "$tier_file" 2>/dev/null |
        tr -d '\r' |
        tr '\t' ' ' |
        sed 's/^ *//; s/ *$//; s/  */ /g')

    # Exactly two fields. One field is an older format that named no branch, so
    # a reused worktree would inherit its tier.
    case "$tier_line" in
        *' '*' '*) return 1 ;;
        *' '*) ;;
        *) return 1 ;;
    esac

    tier_for=${tier_line% *}
    tier=$(printf '%s' "${tier_line##* }" | tr 'A-Z' 'a-z')

    # A detached head reads as `HEAD`, which names no branch and would match
    # every later detached checkout.
    [ "$tier_branch" != "HEAD" ] || return 1

    # A declaration belongs to one branch.
    [ "$tier_for" = "$tier_branch" ] || return 1

    [ "$tier" = "$IMPLEMENT_TIER" ] || return 1
    printf '%s' "$tier"
}

# --- worktree-guard ---------------------------------------------------------

# The owner's private files in the repository root: his broker login and his
# real trading setup. Reading them is allowed, since a launch and a login need
# it; no edit tool and no shell command changes them.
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
                if (q == "" && c == "#" && (i == 1 || substr(s, i - 1, 1) ~ /[ \t\n;|&(){}]/)) {
                    while (i < n && substr(s, i + 1, 1) != "\n") i++
                    continue
                }
                if (c ~ /[;|&\n]/) c = q == "" ? "\n" : " "
                else if (c ~ /[(){}]/) c = " " c " "
                else if (c ~ /[,\t]/) c = " "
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
        $0 ~ "(^|[^a-z0-9_-])git" opts "push( |$)" { hit = 1 }
        $0 ~ "(^|[^a-z0-9_-])git" opts "commit( |$)" { commit = 1; if (/ -[acefmqsv]*n[acefmqsv]*( |$)/) hit = 1 }
        /--no-veri/ { skip = 1 }
        $0 ~ "(^|[^a-z0-9_-])git" opts "reset .*--ha" { hit = 1 }
        $0 ~ "(^|[^a-z0-9_-])git" opts "clean .*-[a-z-]*f" { hit = 1 }
        $0 ~ "(^|[^a-z0-9_-])git" opts "(checkout|restore)( .*)? (\\./?|:/|\\*)( |$)" { hit = 1 }
        $0 ~ "(^|[^a-z0-9_-])gh" opts "pr" opts "(merge|ready)( |$)" { hit = 1 }
        $0 ~ "(^|[^a-z0-9_-])gh" opts "api .*(merge( |$)|graphql|draft| -x| -f|--method|--field|--raw-field|--input)" { hit = 1 }
        END { exit !(hit || (commit && skip)) }'
}

# Reads statements, one per line, and prints `kill` when they stop a process
# picked by the app's name or folder and `private` when they write, move or
# delete one of the owner's private files: by a shell command, a redirect or a
# script's call, the file named there or in a variable set earlier.
owner_harm() {
    awk -v name="($PRIVATE_FILES|(cedro|quantick-real)[.a-z]*[*?[][^ ]*)" '
        BEGIN {
            # Named bare, or in a folder that is or may be the repository
            # root: a copy under the same name elsewhere is not the file.
            file = "([^ >]*(quantick|[.]|[$][^ /]*|[})])/)?" name "([^a-z0-9._-]|$)"
            cmd = "^ *([$][a-z_]+ *= *)?(cmd /c )?"
            write = cmd "(rm|del|erase|unlink|shred|truncate|tee|mv|move|ren|rename|ri|mi|rni|sc|ac|clc|ni|(remove|move|rename|new)-item|(set|add|clear)-content|out-file|tee-object)([.]exe)? "
            copy = cmd "(cp|mv|move|copy|copy-item|move-item|cpi|install|ln)([.]exe)? "
            call = "(remove|unlink|rename|replace|move|delete|rm|rmsync|(write|append)(file|all)[a-z]*) *[(]"
        }
        {
            l = tolower($0); sub(/^#in /, "", l)
            script = l ~ /^#data / && l !~ /^#data (cat|tee|git|gh|-)( |$)/
            if (l ~ /^#/ && !script) next
            gsub(/["\047]/, "", l); gsub(/[,\t]/, " ", l); gsub(/\\/, "/", l)
            for (v in held) gsub("[$][{]?(env:)?" v "[}]?([^a-z0-9_]|$)", "cedro.txt ", l)
            if (l ~ ("^ *(export )?[$]?(env:)?[a-z_][a-z0-9_]* *= *([$][(].*[)]/|(join|resolve)-path .*)?[^ ]*" name " *$")) {
                v = l; sub(/ *=.*/, "", v); sub(/^ *(export )?[$]?(env:)?/, "", v); held[v] = 1
            }
            # Bash reads `$(pwd)/<file>` as a line of its own after the bracket.
            tail = rest-- > 0 && l ~ ("^/?" name " *$")
            if (tail && holder != "") held[holder] = 1
            text = l ~ /^ *((git|gh|echo|printf|rg|sed|cat|head|tail|cargo|write-output|write-host)( |$))/
            if (l ~ ("(^|[^-=])> *" file) || l ~ (write "(.* )?" file) || (inner && l ~ ("(^|[ (])" file)) || (tail && holder == "") ||
                (inner_copy && l ~ ("^ *[^ ]+ +" file)) ||
                l ~ (copy ".* " file " *(-[a-z]+ *)*([0-9*]*>.*)?$") ||
                l ~ (copy ".*" name " +(-destination +)?([.]|[^ ]*quantick)/?( +-[a-z]+)* *$") ||
                l ~ ("^ *(curl|wget|sort|iwr|invoke-webrequest) .*(-o|--output|-outfile) *" file) || l ~ ("(-destination|of=) *" file) ||
                l ~ ("^ *(sed|perl) (.* )?-[a-z]*i[^ ]* (.* )?" file) || l ~ ("^ *find ([^ ]*quantick|[.]|[$][^ ]*)/? .*" name ".*(-delete|-exec +(rm|mv|sh|sed) )") ||
                l ~ (call "[^)]*" file) || l ~ ("copy[a-z0-9]* *[(] *[^ )]+ +" file) ||
                l ~ (name " +(mode=)?[wa]b?[+]?( |[)]|$)") || l ~ (name " *[)][.](write_|unlink|rename|replace)")) print "private"
            # PowerShell has the path a write names on the next line, inside the bracket.
            inner = l ~ /[(] *$/ && (inner || l ~ ("(" write "(.* )?|" call ")[(]? *$"))
            inner_copy = l ~ /copy *[(] *$/
            if (l ~ /^ *[a-z_][a-z0-9_]*=[$]$/) { rest = 2; holder = l; gsub(/[ =$]/, "", holder) }
            else if (l ~ /[$]$/ && (l ~ write || l ~ copy || l ~ /> *[$]$/ || l ~ /^ *(sed|perl) (.* )?-[a-z]*i/)) { rest = 2; holder = "" }
            if (script) next
            if (text) next

            # grep and awk pick a process only out of a process list.
            filter = l ~ /^ *(grep|findstr|select-string|sls|awk)(\.exe)? /
            lists = filter ? listed : carry || l ~ /(^|[ \/])(get-process|gps|ps|pgrep|pidof|tasklist)(\.exe)?( |$)|getprocess|win32_process|-(like|match|eq|name) |name=|\.(startswith|contains) *\(/
            if (lists) listed = 1
            # PowerShell breaks after `(`: the argument is on the next line.
            carry = lists && l ~ /\( *$/
            kills = !filter && (l ~ /(^|[ \/])(stop-process|spps|kill|taskkill|pkill|killall|tskill)(\.exe)?( |$)/ || l ~ /\.(kill|closemainwindow|terminate) *\(/ || l ~ /(wmic|cimmethod|ciminstance).*(terminate|delete)|remove-ciminstance/)
            # A path naming the project folder is the app only where processes
            # are picked by path; elsewhere it may hold a pid file.
            if (!lists && l !~ /pkill/) gsub(/quantick[^ \/]*\//, "", l)
            app = l ~ /quantick/ || (kills && l ~ /(^| )(q|qu|qua|quan|quant|quanti|quantic)[*]?( |$)/)
            by_id = l ~ /(^| )[0-9][0-9]+( |$)/ && l !~ /\$/
            if (kills && (app || (picked && !by_id) || l ~ /(-name|\/im) +\$/)) print "kill"
            if (kills && !by_id && l ~ /(\$|\(|(^|[ \/])kill( -[^ ]+)*) *$/) open = 1
            if (lists && app) { picked = 1; if (open) print "kill" }
        }'
}

# Deny stopping the owner's app by name and changing his private files. `$1`
# is what `shell_statements` or `powershell_text` read in the command.
deny_owner_harm() {
    case "$(printf '%s\n' "$1" | owner_harm)" in
        *private*) deny '"This changes a private file of the owner. Read it if you must; ask him to change it himself."' ;;
        *kill*) deny '"This could stop the app the owner is trading in. Stop only a process you started, alone, by its number: `Stop-Process -Id <pid>` or `kill <pid>`."' ;;
    esac
}

# Deny a push that rewrites or writes `main`, a commit past its hooks and a
# command that throws away the main checkout's changes, in statements `$1`.
deny_git_harm() {
    here=$(normalize_path "$(json_string_field cwd)")
    outer=
    while IFS= read -r line; do
        case "$line" in
            '#cd '* | '#push '* | '#discard '*)
                to=${line#* }
                case "$to" in *\\*) to=$(normalize_path "$to") ;; esac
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
# rather than from anywhere else on the line.
gh_statement() {
    printf '%s\n' "$1" |
        grep -E "^$2([[:space:]]|$)" |
        head -n 1
}

# True when statements `$1` run `$2`.
has_statement() {
    printf '%s\n' "$1" | grep -qE "^$2([[:space:]]|\$)"
}

# True when statements `$1`, outside those already judged and outside `git`
# statements and the heredocs `git` or `gh pr|issue|release|gist` read as
# text (a commit message, a PR body; `gh alias` and `gh extension` input may
# be a program and is rescanned), still spell a gated call once flattened.
# See its use in `pr_gate`.
unknown_gated() {
    # `#unknown`: the splitter met a `gh` whose subcommand comes from stdin.
    printf '%s\n' "$1" | grep -qx '#unknown' && return 0
    printf '%s\n' "$1" |
        grep -vE '^(git( |$)|#data (git|gh (pr|issue|release|gist)) |#in |gh pr (merge|ready|create)( |$)|gh api( |$))' |
        tr -d "'\"\\\\\$\`{}," | tr 'A-Z\t' 'a-z ' |
        sed 's/[0-9]*>>* *\/dev\/null//g; s/[0-9]*>&[0-9]//g' |
        grep -qE 'gh +pr +(merge|ready)|gh +api.*(/merge|graphql|draft)'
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

# The statement with its quoted spans blanked out, so an argument is read from
# what the command *does* rather than from what a title or a body says.
#
# Not a shell parser: what it cannot understand it leaves in place, and
# anything left in place is read as an argument, which errs towards gating.
unquoted_arguments() {
    printf '%s' "$1" | sed 's/"[^"]*"/ /g; s/'"'"'[^'"'"']*'"'"'/ /g'
}

# The PR number the statement names, or nothing.
#
# Exactly one whole word of digits, or none: with two, the operand cannot be
# told from a flag's value, and the gate would check the wrong PR.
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

# What the raw command `$1` may hold, by a pattern match that starts no process:
# a spawn costs tens of milliseconds on Windows and every shell call comes here.
# It may only match too much, which costs time; a miss would skip the rule. A
# line break is still the two characters `\n` here.
# `has_gh`: `gh` (or `gh.exe`, or `gh` and a JSON `\t`) before `pr` or `api`.
# `has_git`: a git command `deny_git_harm` judges.
# `has_harm`: a way to stop a process, or the name of a private file.
classify() {
    has_gh= has_git= has_harm=
    case "$1" in
        *[gG][hH][[:space:].\\]*[pP][rR]* | *[gG][hH][[:space:].\\]*[aA][pP][iI]*) has_gh=1 ;;
    esac
    case "$1" in
        *[gG][iI][tT]*push* | *[gG][iI][tT]*commit*--no-v* | *[gG][iI][tT]*commit*\\[nrt]-*n* | \
            *[gG][iI][tT]*commit*[!a-zA-Z0-9]-n* | *[gG][iI][tT]*commit*[!a-zA-Z0-9]-[a-zA-Z]n* | \
            *[gG][iI][tT]*commit*[!a-zA-Z0-9]-[a-zA-Z][a-zA-Z]n* | *[gG][iI][tT]*commit*[!a-zA-Z0-9]-[a-zA-Z][a-zA-Z][a-zA-Z]n* | \
            *[gG][iI][tT]*commit*[!a-zA-Z0-9]-[a-zA-Z][a-zA-Z][a-zA-Z][a-zA-Z]n* | \
            *[gG][iI][tT]*reset*--ha* | *[gG][iI][tT]*clean*-*f* | \
            *[gG][iI][tT]*checkout*[!a-zA-Z0-9_/-][.:*]* | *[gG][iI][tT]*checkout*\\[nrt][.:*]* | \
            *[gG][iI][tT]*restore*[!a-zA-Z0-9_/-][.:*]* | *[gG][iI][tT]*restore*\\[nrt][.:*]*) has_git=1 ;;
    esac
    case "$1" in
        *[kK][iI][lL][lL]* | *[sS][tT][oO][pP]-[pP]* | *[sS][pP][pP][sS]* | *[tT][eE][rR][mM][iI][nN][aA][tT][eE]* | \
            *[cC][lL][oO][sS][eE][mM][aA][iI][nN]* | *[wW][mM][iI][cC]* | *[cC][iI][mM][iI][nN][sS][tT][aA][nN][cC][eE]* | \
            *[cC][eE][dD][rR][oO][.*?[]* | *[qQ][uU][aA][nN][tT][iI][cC][kK]-[rR][eE][aA][lL]*) has_harm=1 ;;
    esac
}

pr_gate() {
    gate_raw=$(json_string_field command)
    classify "$gate_raw"
    [ -n "$has_gh$has_git$has_harm" ] || exit 0
    # Only what may ask GitHub needs the deadline, and the child it costs.
    [ -n "$has_gh" ] || pr_gate_deep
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
    if [ -z "${gate_raw:-}" ]; then
        gate_raw=$(json_string_field command)
        classify "$gate_raw"
    fi
    command=$(json_command "$gate_raw")
    case "$input" in
        *'"tool_name":"PowerShell"'* | *'"tool_name": "PowerShell"'*)
            gate_lines=$(powershell_text "$command")
            # What runs in brackets is a statement of its own to the first rule.
            [ -z "$has_harm" ] || deny_owner_harm "$(printf '%s\n' "$gate_lines" | sed 's/[(){}]/&\n/g')"
            [ -n "$has_gh$has_git" ] && powershell_gated "$gate_lines" &&
                deny '"Guarded git and gh commands run through the Bash tool, where this gate can read them: `cd <worktree> && <command>`."'
            exit 0
            ;;
    esac
    gate_lines=$(shell_statements "$command")
    [ -z "$has_harm" ] || deny_owner_harm "$gate_lines"
    [ -z "$has_git" ] || deny_git_harm "$gate_lines"
    [ -n "$has_gh" ] || exit 0

    # `gh api` reaches the endpoints behind `gh pr merge` and `gh pr ready`
    # with none of the flags this gate reads, so it never carries them.
    api_ships_pr "$gate_lines" &&
        deny '"`gh api` does not merge, enqueue or un-draft a PR past this gate; use `gh pr merge` or `gh pr ready <number>`, which it checks."'

    # Recognition is not proof. Text the splitter did not read as a gated
    # statement, flattened (quotes, escapes, `$`, braces and commas removed,
    # lower-cased), still spelling a gated call means the gate cannot tell what
    # runs, and unknown is not a pass: ask. Statements it already judged, and
    # `git` statements with their heredocs, whose text is a commit message, are
    # not rescanned. Beside a recognised gated statement it is a refusal, since
    # the two cannot share one check.
    gate_unknown=
    unknown_gated "$gate_lines" && gate_unknown=1

    # Tested most-restrictive first, and that order is the rule. Creating a PR
    # is free; it is read only so that nothing unreadable runs beside it.
    if has_statement "$gate_lines" "gh pr merge"; then
        gate_action=merge
    elif has_statement "$gate_lines" "gh pr ready"; then
        gate_action=ready
    elif has_statement "$gate_lines" "gh pr create"; then
        gate_action=create
    elif [ -n "$gate_unknown" ]; then
        ask "\"pr-gate cannot tell whether this command runs \`gh pr merge|ready\` or a \`gh api\` merge or un-draft. Run a gated command as its own plain statement; approve only if the text merely mentions one.\""
    else
        exit 0
    fi
    [ -z "$gate_unknown" ] ||
        deny '"Run the gated command alone: something beside it spells another gated call the gate cannot read, and the two cannot share one check."'
    if [ "$gate_action" = create ]; then
        # A quoted `$( )` in a title or body runs too.
        gate_nested=$(printf '%s\n' "$gate_lines" | sed -n 's/^#in //p')
        if has_statement "$gate_nested" "gh pr (merge|ready)" || api_ships_pr "$gate_nested"; then
            deny '"Run the gated command alone: this one runs inside the text of another command."'
        fi
        exit 0
    fi

    dir=$(effective_dir "$command" "$(normalize_path "$(json_string_field cwd)")")
    [ -d "$dir" ] || exit 0
    gate_head=$(git -C "$dir" rev-parse HEAD 2>/dev/null)

    # No agent merges to `main` by hand: after handoff it enables auto-merge
    # pinned to the reviewed HEAD, and GitHub merges once `ci-ok` passes.
    # Refused before any network call.
    if [ "$gate_action" = merge ]; then
        gate_pr=$(pinned_auto_merge "$command" "$gate_head") ||
            deny '"No agent merges to main by hand. After handoff enable auto-merge alone, as `gh pr merge <number> --auto --merge|--squash --match-head-commit <reviewed HEAD>` with the sha written out; no immediate merge, --admin, --no-verify, alternate repository or chained command."'

        # The ruleset's required `ci-ok` holds the auto-merge until full CI is
        # green, so the merge owes only its own PR's identity here.
        gate_identity=$(cd "$dir" && gh pr view "$gate_pr" --json baseRefName,headRefName,headRefOid,state,isDraft,isCrossRepository \
            --jq '[.baseRefName,.headRefName,.headRefOid,.state,(.isDraft|tostring),(.isCrossRepository|tostring)] | join(" ")' 2>/dev/null)
        [ "$gate_identity" = "$MAIN_BRANCH $(git -C "$dir" symbolic-ref --quiet --short HEAD 2>/dev/null) $gate_head OPEN false false" ] ||
            deny '"Auto-merge names the open, non-draft PR from this branch into main, its head at this reviewed HEAD, after a fetch."'
        exit 0
    fi

    # An `implement` branch opens non-draft, and `ci-ok` holds its auto-merge.
    [ -n "$gate_head" ] || exit 0
    [ "$(declared_tier "$dir")" != "$IMPLEMENT_TIER" ] || exit 0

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

case "$mode" in
    worktree-guard) worktree_guard ;;
    pr-gate) pr_gate ;;
    pr-gate-deep) pr_gate_deep ;;
    *) exit 0 ;;
esac
