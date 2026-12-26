#!/bin/sh
# Agent guardrails for quantick. See .claude/hooks/README.md.
#
#   worktree-guard    PreToolUse on Edit|Write|NotebookEdit. Denies a write
#                     to tracked source in the main checkout, whatever it has
#                     checked out ("one goal, one worktree"), and any write to
#                     the owner's private files.
#   pr-gate           PreToolUse on Bash|PowerShell. Denies destructive
#                     commands (see `deny_owner_harm` and `deny_git_harm`), a
#                     `gh api` merge or branch write, and every `gh pr merge`
#                     but head-pinned auto-merge into main; `ci-ok` holds that
#                     until CI is green. Fails closed at its own deadline.
#
# pr-gate matches the command's text (`command_text`, `powershell_text`); it
# does not work out what the shell would run, and it denies when unsure. What
# it cannot see is listed in README.md.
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
                    if (h == "000a") out = out "\n"
                    else if (h == "0026") out = out "&"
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

# Bash command `$1` as plain text for the rules below, one line per rough
# statement: split on `;`, `|`, `&`, brackets, backticks and line breaks, with
# quotes and escapes dropped. `$2` says which of two readings to print:
#   words  what stands in quotes, `$( )` or backticks stays on its line, so no
#          argument is cut off. A separator kept that way prints as the byte
#          \002, a quoted `>` as \001 and a quoted `<` as \003. The lines of
#          here-documents follow at the end, after `#all`, as `- <line>`
#   split  quotes count for nothing, so whatever a quoted text could run
#          starts a line of its own
# Brackets of a subshell print as `#(` and `#)`.
command_text() {
    printf '%s' "$1" | awk -v split_all="$([ "$2" = split ] && echo 1)" '
        function quoted(t) { gsub(/>/, "\001", t); gsub(/</, "\003", t); return t }
        { s = s $0 "\n" }
        END {
            n = length(s); q = ""
            for (i = 1; i <= n; i++) {
                c = substr(s, i, 1); two = substr(s, i, 2); before = last; last = ""
                if (c == "\\" && q != "\047") {
                    c = substr(s, ++i, 1)
                    if (c == "\n" || c ~ /["\047]/) continue
                    if (q == "$" && c ~ /[nrt]/) c = " "
                    if (c ~ /[;|&()`]/) c = split_all ? "\n" : " "
                    if (!split_all) c = quoted(c)
                    out = out (c ~ /[A-Za-z0-9]/ ? "\\" : "") c
                    continue
                }
                if (split_all) { if (c ~ /["\047]/) continue }
                else {
                    if (q == "" && two == "$\047") { q = "$"; i++; continue }
                    if (q == "" && two == "$\"") continue
                    if (q == "" && c ~ /["\047]/) { q = c; continue }
                    if (q != "" && c == (q == "$" ? "\047" : q)) { q = ""; continue }
                    if (c ~ /["\047]/) continue
                    if (q == "" && c == "#" && (i == 1 || before ~ /[ \t\n;|&(]/)) {
                        for (note = ""; (c = substr(s, i, 1)) != "\n"; i++) note = note c
                        gsub(/["\047`]/, "", note); gsub(/[;|&]/, " \002 ", note)
                        out = out (depth ? " \002 " : "\n") note
                        i--; last = "#"; continue
                    }
                    if (two == "<<" && substr(s, i + 2, 1) != "<" && before != "<" && (q == "" || depth)) {
                        mark = substr(s, i + 2); tabs = sub(/^-/, "", mark); sub(/^[ \t]+/, "", mark)
                        sub(/[ \t\n;&|<>()].*/, "", mark); gsub(/[\\"\047]/, "", mark)
                    }
                    if (c == "\n" && mark != "") {
                        rest = substr(s, i); if (tabs) gsub(/\n\t+/, "\n", rest)
                        end = index(rest, "\n" mark "\n")
                        if (end) {
                            body = quoted(substr(rest, 1, end - 1)); gsub(/\\\n/, "", body)
                            gsub(/["\047]/, "", body); gsub(/`/, " ", body); gsub(/[;|&]/, " \002 ", body); gsub(/[(]/, "( ", body)
                            bodies = bodies body
                            s = substr(rest, end + length(mark) + 1); n = length(s); i = 0
                        }
                        mark = ""
                        if (end) continue
                    }
                }
                last = c
                if (c == "\t") c = " "
                # `>|`, `>&`, `<&` and `&>` are redirects, not separators.
                else if (c ~ /[|&]/ && (before ~ /[<>]/ || two == "&>")) c = c
                else if (c ~ /[;|&\n]/) c = q == "" && !depth ? "\n" : " \002 "
                else if (q != "" && !depth && c ~ /[<>]/) c = quoted(c)
                else if (c == "`") {
                    if (split_all) c = "\n"
                    else if (q ~ /[$\047]/) c = " "
                    else if (tick && tick == depth) { c = ")"; depth--; tick = 0 }
                    else if (!tick) { c = "$( "; opened[++depth] = q; tick = depth }
                    else c = " "
                }
                # `$( )`, `<( )` and what they hold belong to the statement
                # around them; a bracket counts in the quotes it was opened in.
                else if (c == "(") {
                    if (!split_all && q !~ /[$\047]/ && (depth ? q == opened[depth] : before ~ /[$<>]/)) opened[++depth] = q
                    c = q == "" && !depth ? "\n#(\n" : "( "
                }
                else if (c == ")") {
                    if (depth && q == opened[depth] && depth != tick) depth--
                    else if (q == "" && !depth) c = "\n#)\n"
                }
                out = out c
            }
            if (bodies != "") { gsub(/\n/, "\n- ", bodies); out = out "\n#all" bodies }
            print out
        }' | grep -v '^ *$'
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
        $0 ~ "(^|[^a-z0-9_-])gh" opts "pr" opts "merge( |$)" { hit = 1 }
        $0 ~ "(^|[^a-z0-9_-])gh" opts "api .*(merge( |$)|graphql| -x| -f|--method|--field|--raw-field|--input)" { hit = 1 }
        END { exit !(hit || (commit && skip)) }'
}

# Reads rough statements, one per line, and prints `kill` when they stop a process
# picked by the app's name or folder and `private` when they write, move or
# delete one of the owner's private files: by a shell command, a redirect or a
# script's call, the file named there or in a variable set earlier.
owner_harm() {
    awk -v name="($PRIVATE_FILES|(cedro|quantick-real)[.a-z]*[*?[][^ ]*)" '
        BEGIN {
            # Named bare, or in a folder that is or may be the repository
            # root: a copy under the same name elsewhere is not the file.
            file = "([^ >]*(quantick|[.]|[$][^ /]*|[})])/)?" name "([^a-z0-9._-]|$)"
            cmd = "(^|[^a-z0-9_.-])"
            write = cmd "(rm|del|erase|unlink|shred|truncate|tee|mv|move|ren|rename|ri|mi|rni|sc|ac|clc|ni|(remove|move|rename|new)-item|(set|add|clear)-content|out-file|tee-object)([.]exe)? "
            copy = cmd "(cp|mv|move|copy|copy-item|move-item|cpi|install|ln)([.]exe)? "
            call = "(remove|unlink|rename|replace|move|delete|rm|rmsync|(write|append)(file|all)[a-z]*) *[(]"
        }
        function writes_private(l) {
            return l ~ ("(^|[^-=])[>\001][|&]? *" file) || l ~ (write "(.* )?" file) || (inner && l ~ ("(^|[ (])" file)) ||
                (inner_copy && l ~ ("^ *[^ ]+ +" file)) ||
                l ~ (copy ".* " file " *(-[a-z]+ *)*([0-9*]*>.*)?$") ||
                l ~ (copy ".*" name " +(-destination +)?([.]|[^ ]*quantick)/?( +-[a-z]+)* *$") ||
                l ~ (cmd "(curl|wget|sort|iwr|invoke-webrequest) .*(-o|--output|-outfile) *" file) || l ~ ("(-destination|of=) *" file) ||
                l ~ (cmd "(sed|perl) (.* )?-(-in-place|[a-z]*i)[^ ]* (.* )?" file) ||
                l ~ (cmd "(git (.* )?add|gh gist|curl) (.*[ =@])?" file) || l ~ (cmd "find ([^ ]*quantick|[.]|[$][^ ]*)/? .*" name ".*(-delete|-exec +(rm|mv|sh|sed) )") ||
                l ~ (call "[^)]*" file) || l ~ ("copy[a-z0-9]* *[(] *[^ )]+ +" file) ||
                l ~ (name " +(mode=)?[wa]b?[+]?( |[)]|$)") || l ~ (name " *[)][.](write_|unlink|rename|replace)")
        }
        {
            if (/^#([()]|all)$/) next
            l = tolower($0)
            gsub(/["\047]/, "", l); gsub(/[,\t]/, " ", l); gsub(/\\/, "/", l)
            for (pass = 1; pass <= 2; pass++) {
                for (v in held) gsub("[$][{]?(env:)?" v "[}]?([^a-z0-9_]|$)", "cedro.txt ", l)
                more = l
                while (match(more, "(^| )[$]?(env:)?[a-z_][a-z0-9_]* *= *((join|resolve)-path .*)?[^ ]*" name "( |$)")) {
                    v = substr(more, RSTART, RLENGTH); more = substr(more, RSTART + RLENGTH)
                    sub(/ *=.*/, "", v); sub(/^ *[$]?(env:)?/, "", v); held[v] = 1
                }
                # `$(pwd)/<file>` is a path like `$x/<file>`: read it both ways.
                if (pass == 1) { whole = l; while (gsub(/[$][(][^()]*[)]/, "$x", l)) ; }
            }
            text = l ~ /^ *((git|gh|echo|printf|rg|sed|cat|head|tail|cargo|write-output|write-host)( |$))/
            # Each piece between separators too: some rules look at its end.
            count = split(whole "\002" l, pieces, "\002"); pieces[++count] = whole; pieces[++count] = l
            for (i = 1; i <= count; i++) {
                piece = pieces[i]; sub(/ #.*/, "", piece)
                if (writes_private(pieces[i]) || writes_private(piece)) print "private"
            }
            # PowerShell has the path a write names on the next line, inside the bracket.
            inner = l ~ /[(] *$/ && (inner || l ~ ("(" write "(.* )?|" call ")[(]? *$"))
            inner_copy = l ~ /copy *[(] *$/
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
# is what `command_text` or `powershell_text` read in the command.
deny_owner_harm() {
    case "$(printf '%s\n' "$1" | owner_harm)" in
        *private*) deny '"This changes a private file of the owner. Read it if you must; ask him to change it himself."' ;;
        *kill*) deny '"This could stop the app the owner is trading in. Stop only a process you started, alone, by its number: `Stop-Process -Id <pid>` or `kill <pid>`."' ;;
    esac
}

# Directory `$2` as seen from directory `$1`; one this cannot read is `$1`.
directory_from() {
    to=$2
    case "$to" in *\\*) to=$(normalize_path "$to") ;; esac
    case "$to" in
        /* | ?:/*) ;;
        '~'*) to="$HOME${to#?}" ;;
        *) to="$1/$to" ;;
    esac
    [ -d "$to" ] || to=$1
}

# What the git calls in text `$1` destroy, one finding per line: `force`,
# `push-main` and `no-verify` outright; `push <dir>` when the branch checked
# out there names the target; `discard <dir>` when it throws away the changes
# of the checkout there. `cd <dir>` moves, `also <dir>` may have moved, and
# brackets pass through.
git_findings() {
    printf '%s\n' "$1" | awk '
        function bare(w) { gsub(/[\\)\001\003]/, "", w); return w }
        # Judges the words up to `end`.
        function judge(j, end,    w, dir, take, opts, verb, pos, loose, n, staged, tree) {
            # A quoted redirect may have added words: do not trust their count.
            dir = "."; loose = /[\001\003]/
            for (; j <= end; j++) {
                w = bare($j)
                if (w ~ /^-/) {
                    opts = 1; take = w == "-C" || w == "--work-tree"
                    # A second `-C` starts from the first.
                    if (take && dir != ".") print "also " dir
                    if (take) dir = ""
                    if (w ~ /^--work-tree=/) dir = substr($j, 13)
                }
                else if (w ~ /^(push|commit|reset|clean|checkout|restore)$/) { verb = w; break }
                else if (!opts) return
                else if (take) dir = dir (dir == "" ? "" : " ") $j
            }
            if (dir == "") dir = "."
            for (j++; j <= end; j++) {
                w = bare($j)
                if (w == "") continue
                if (verb == "push") {
                    if (w ~ /^--for/ || w ~ /^-[a-zA-Z]*f/ || w ~ /^\+/) print "force"
                    if (w ~ /^--(al|br|mi)/) print "push-main"
                    if (w ~ /^(-o|--push-option|--receive-pack|--exec|--repo)/) loose = 1
                    if (w ~ /^-/) continue
                    pos++
                    if (w ~ /[$]/ || w == "HEAD" || w == "@") print "push " dir
                    sub(/^.*:/, "", w); sub(/^(refs\/)?heads\//, "", w)
                    if (w == "main" || w == "" || w == "*") print "push-main"
                }
                else if (verb == "commit") { if (w ~ /^--no-veri/ || w ~ /^-[^-mFCctSu]*n/) print "no-verify" }
                else if (verb == "reset") { if (w ~ /^--ha/) n = 1 }
                else if (verb == "clean") { if (w ~ /^--f/ || w ~ /^-[^-e]*f/) n = 1 }
                else {
                    if (w ~ /^(\.\/?|:\/|\*)$/) n = 1
                    if (w ~ /^(--staged|-S)$/) staged = 1
                    if (w ~ /^(--w|-[a-zA-Z]*W)/) tree = 1
                }
            }
            if (verb == "push" && (pos < 2 || loose)) print "push " dir
            if (n && !(verb == "restore" && staged && !tree)) print "discard " dir
        }
        # Each git call is judged to the end of its line, where an argument may
        # stand behind a quoted separator, and only up to that separator, where
        # the next command must not excuse it.
        function gits(    i, k, w) {
            for (i = 1; i <= NF; i++) {
                w = $i; sub(/[)]$/, "", w)
                if (i > 1 && w ~ /^(cd|pushd)$/) print "also " bare($(i + 1 + ($(i + 1) == "--")))
                if (tolower(w) !~ /(^|[^a-z0-9_.-])git([.]exe)?$/ && w !~ /^[$][A-Za-z0-9_{}]+$/) continue
                for (k = i; k < NF && $(k + 1) != "\002"; k++) ;
                judge(i + 1, k)
                if (k < NF) judge(i + 1, NF)
            }
        }
        /^#([()]|all)$/ { print; next }
        {
            gits()
            # Again without what brackets hold, whose words belong to another
            # call, and without redirects, which may touch a flag or add words.
            whole = $0; line = $0; more = 0
            while (gsub(/[$<>]?[(][^()]*[)]/, "$x", line)) more = 1
            if (more) { $0 = line; gits() }
            if (gsub(/[0-9&]*[<>]+[&|]? *[^ ]*/, " ")) gits()
            $0 = whole
            if (gsub(/[0-9&]*[<>]+[&|]? *[^ ]*/, " ")) gits()
            if ($1 == "popd" || ($1 == "cd" && $2 == "-")) print "#all"
            else if ($1 ~ /^(cd|pushd)$/) {
                to = $0; sub(/^ *(cd|pushd) *((-[LPe@]+|--) +)*/, "", to); sub(/ +$/, "", to)
                print "cd " to
            }
        }'
}

# Deny a push that rewrites or writes `main`, a commit past its hooks and a
# command that throws away the main checkout's changes, in text `$1`. `dirs`
# holds every directory, `|` between them, the command may be in by then.
deny_git_harm() {
    dirs=$(normalize_path "$(json_string_field cwd)")
    seen=$dirs outer=
    while read -r finding where; do
        case "$finding" in
            '#(') outer="$dirs
$outer" ;;
            '#)') [ -z "$outer" ] || { dirs=${outer%%"
"*}; outer=${outer#*"
"}; } ;;
            '#all') dirs=$seen ;;
            force) deny '"No force-push: add a new commit on top, or push the work to a new branch. Text that only mentions one belongs in a file."' ;;
            no-verify) deny '"No commit past its hooks: run it without `--no-verify` or `-n` and fix what the hook reports. A message that mentions them belongs in a file: `git commit -F <file>`."' ;;
            cd | also | push | discard)
                moved=
                IFS='|'
                for from in ${dirs:-/}; do
                    unset IFS
                    directory_from "$from" "$where"
                    moved="$moved|$to"
                    [ "$finding" != discard ] || ! in_main_checkout "$to" ||
                        deny '"This throws away changes in the main checkout, where the owner keeps his files. Run it in your own worktree, as `git -C <worktree path> ...` with the path written out."'
                    [ "$finding" = push ] || continue
                    case "$(git -C "$to" symbolic-ref --quiet --short HEAD 2>/dev/null) $(git -C "$to" rev-parse --abbrev-ref '@{push}' 2>/dev/null)" in
                        "$MAIN_BRANCH "* | *"/$MAIN_BRANCH") finding=push-main ;;
                    esac
                done
                unset IFS
                case "$finding" in
                    cd) dirs=${moved#|} ;;
                    also) dirs="$dirs$moved" ;;
                esac
                seen="$seen|$dirs"
                ;;
        esac
        [ "$finding" != push-main ] ||
            deny "\"Nobody pushes to \`$MAIN_BRANCH\`: push your task branch by name, \`git push -u origin <prefix>/<slug>\`, and open a PR.\""
    done <<EOF
$(git_findings "$1")
EOF
}

# --- pr-gate ----------------------------------------------------------------

# What the gh calls in text `$1`, both readings of the command, may do:
#   merge  run `gh pr merge`, or a `gh pr` subcommand this cannot read
#   api    merge or enqueue a PR, or write a branch or a file, through
#          `gh api`: REST `pulls/<n>/merge`, `git/refs`, `merges`, `contents/`
#          with a writing method or field, or a GraphQL call that names such a
#          mutation or takes its query from a file or a variable
#   other  run a group gh does not ship, which is an alias or an extension
#          that may merge, or take its subcommand from `xargs`
# A `git commit`, `log` or `tag` line only mentions what it names: anything its
# quotes could run is a line of its own in the `split` reading. A command with
# a `\` before a line break gets no such trust, since a comment or a quoted
# text may end where the reading joins the lines.
gh_findings() {
    case "$command" in
        *'\
'*) joined=1 ;;
        *) joined= ;;
    esac
    printf '%s\n' "$1" | awk -v joined="$joined" '
        BEGIN {
            opts = "( +-[^ ]+( +[^- ][^ ]*)*)* +"
            gh = "(^|[^a-z0-9_-])gh([.]exe)?"
            any = "(" gh "[)]?|[$][a-z0-9_{}]+)" opts
            redirect = "[0-9&]*[<>]+[&|]? *[^ ]*"
            shipped = "^(auth|browse|codespace|gist|issue|org|pr|project|release|repo|cache|run|workflow|label|secret|variable|ssh-key|gpg-key|api|search|status|config|completion|help|version|ruleset|attestation|preview|agent-task)$"
        }
        function judge(l,    word) {
            # `gh 2>&1 pr merge` is a merge too.
            word = l
            if (gsub(redirect, " ", word)) judge(word)
            word = l; gsub(/[0-9&]*[<>]+[&|]?/, " ", word)
            if (word ~ any "pr" opts "merge") print "merge"
            if (l ~ any "pr" opts "merge" || l ~ gh opts "pr" opts "[^ ]*[$*?[{]" || l ~ gh opts "pr *$") print "merge"
            if (l ~ any "api( |$)") {
                if (l ~ /graphql/ && l ~ /mergepullrequest|enablepullrequestautomerge|enqueuepullrequest|mergebranch|updaterefs?[^a-z]|deleteref|createcommitonbranch|--input|query=@|[$]/) print "api"
                if (l ~ /pulls\/.*\/merge|git\/refs|\/merges|\/contents\// && l ~ /(-x|--method)[= ]*(post|put|patch|delete|[$])/) print "api"
                if (l ~ /git\/refs|\/merges|\/contents\// && l ~ / (-f|--field|--raw-field|--input)/) print "api"
            }
            if (l ~ "(^|[^a-z0-9_-])xargs (.*[ /])?gh([.]exe)?( |$)") print "other"
            while (match(l, gh " +")) {
                l = substr(l, RSTART + RLENGTH); word = l
                sub(/^((-r|--repo|--hostname) +[^ ]+ +|-[^ ]+ +)*/, "", word); sub(/ .*/, "", word); sub(/[.,:)]+$/, "", word)
                # A redirect target may be quoted words, so nothing may follow it.
                if (word ~ /^[0-9&]*[<>]/) { word = l; gsub(redirect, "", word); if (word ~ /[^ ]/) print "other" }
                else if (word != "" && word !~ /^[-(\002]/ && word !~ shipped) print "other"
            }
        }
        {
            l = tolower($0); gsub(/[$][{]?ifs[}]?/, " ", l)
            if (!joined && l ~ /^ *git (commit|log|tag) / && l !~ /[$][(]/) next
            # `\n` may be a line break to `printf`, or an escaped letter.
            printed = l; gsub(/\\[nrt]/, " ", printed); gsub(/\\/, "", printed); judge(printed)
            if (gsub(/\\/, "", l) && l != printed) judge(l)
        }'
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
    case "$1" in *"
"*) return 1 ;; esac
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
# `has_gh`: the word `gh`, or `merge` however `gh` is spelled.
# `has_git`: a git command `deny_git_harm` judges.
# `has_harm`: a way to stop a process, or the name of a private file.
classify() {
    has_gh= has_git= has_harm=
    case "$1" in
        [gG][hH][!a-zA-Z0-9]* | *[!a-zA-Z0-9][gG][hH][!a-zA-Z0-9]* | *\\[nrt][gG][hH][!a-zA-Z0-9]* | \
            *[mM][eE][rR][gG][eE]*) has_gh=1 ;;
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
    set -f
    gate_words=$(command_text "$command" words)
    gate_split=$(command_text "$command" split)
    if [ -n "$has_harm" ]; then
        deny_owner_harm "$gate_words"
        [ "$gate_split" = "$gate_words" ] || deny_owner_harm "$gate_split"
    fi
    [ -z "$has_git" ] || deny_git_harm "$gate_words"
    [ -n "$has_gh" ] || exit 0

    gate_findings=$(gh_findings "$gate_words
$gate_split")
    case "$gate_findings" in
        '') exit 0 ;;
        *api*) deny '"`gh api` does not merge or enqueue a PR, or write a branch or a file, past this gate; push the branch and use `gh pr merge <number> --auto`, which it checks. Run the gated command alone."' ;;
        *merge*) ;;
        *) deny '"pr-gate cannot tell whether this `gh` call merges: the word after `gh` is not one of its commands, so it may be an alias or an extension, or `xargs` feeds it. Run the gated command alone, as a plain `gh` command; text that only mentions `gh` belongs in a file (`--body-file`, `git commit -F`)."' ;;
    esac

    dir=$(effective_dir "$command" "$(normalize_path "$(json_string_field cwd)")")
    gate_head=$(git -C "$dir" rev-parse HEAD 2>/dev/null)

    # No agent merges to `main` by hand: after handoff it enables auto-merge
    # pinned to the reviewed HEAD, and GitHub merges once `ci-ok` passes.
    # Refused before any network call.
    gate_pr=$(pinned_auto_merge "$command" "$gate_head") ||
        deny '"No agent merges to main by hand. After handoff enable auto-merge alone, as `gh pr merge <number> --auto --merge|--squash --match-head-commit <reviewed HEAD>` with the sha written out; no immediate merge, --admin, --no-verify, alternate repository or chained command. Run the gated command alone; the gate cannot tell a mention from a call, so text that names it belongs in a file (`--body-file`, `git commit -F`)."'

    # The ruleset's required `ci-ok` holds the auto-merge until full CI is
    # green, so the merge owes only its own PR's identity here.
    gate_identity=$(cd "$dir" && gh pr view "$gate_pr" --json baseRefName,headRefName,headRefOid,state,isDraft,isCrossRepository \
        --jq '[.baseRefName,.headRefName,.headRefOid,.state,(.isDraft|tostring),(.isCrossRepository|tostring)] | join(" ")' 2>/dev/null)
    [ "$gate_identity" = "$MAIN_BRANCH $(git -C "$dir" symbolic-ref --quiet --short HEAD 2>/dev/null) $gate_head OPEN false false" ] ||
        deny '"Auto-merge names the open, non-draft PR from this branch into main, its head at this reviewed HEAD, after a fetch."'
    exit 0
}

case "$mode" in
    worktree-guard) worktree_guard ;;
    pr-gate) pr_gate ;;
    pr-gate-deep) pr_gate_deep ;;
    *) exit 0 ;;
esac
