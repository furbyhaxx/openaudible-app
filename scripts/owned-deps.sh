#!/usr/bin/env bash
# Check resolved Git revisions once per upstream, including transitive Cargo dependencies.
set -eu

if [[ ${1:-} == --install ]]; then
    git hook -h 2>&1 | grep -q 'git hook list' || { echo 'Git with configurable hooks is required.' >&2; exit 1; }
    git config --local --replace-all hook.openaudible-deps.command \
        'if test "$(git symbolic-ref -q HEAD)" = refs/heads/dev && test -f scripts/owned-deps.sh; then bash scripts/owned-deps.sh || echo "OpenAudible: dependency check failed" >&2; fi; :'
    git config --local --replace-all hook.openaudible-deps.event post-checkout
    for event in post-merge post-rewrite pre-commit; do
        git config --local --add hook.openaudible-deps.event "$event"
    done
    exit 0
fi

[[ $(git symbolic-ref -q HEAD) == refs/heads/dev ]] || exit 0
[[ -f Cargo.lock ]] || { echo 'OpenAudible: missing Cargo.lock; dependency check skipped.' >&2; exit 0; }
export GIT_TERMINAL_PROMPT=0 GCM_INTERACTIVE=never
upstream=''
while read -r url pin; do
    if [[ $url != "$upstream" ]]; then
        upstream=$url
        head=''
        if refs=$(timeout -k 1 5 git ls-remote "$url" HEAD refs/heads/dev </dev/null 2>/dev/null); then
            head=$(awk '$2 == "HEAD" { tip=$1 } $2 == "refs/heads/dev" { dev=$1 } END { print dev ? dev : tip }' <<<"$refs")
        fi
        if [[ -z $head ]]; then
            echo "OpenAudible: could not check $url; retry with bash scripts/owned-deps.sh when online." >&2
        fi
    fi
    [[ -n $head && $pin != "$head" ]] || continue
    printf 'OpenAudible dev: %s pinned %.12s, upstream %.12s.\n' "$url" "$pin" "$head" >&2
    echo 'Agents: verify ancestry. Catch up behind pins ASAP, including patches and lockfile, and test. Review new features for the backlog and next plan (AGENTS.md).' >&2
done < <(awk -F '"' '
    /^source = "git\+https:\/\/(git\.viitrium\.io|github\.com)\/(nukular|nukular-experiments|furbyhaxx|reinet)\// {
        split($2, parts, "#")
        sub(/^git\+/, "", parts[1])
        sub(/[?].*/, "", parts[1])
        if (parts[1] ~ /\/[[:alnum:]_.-]+$/ && parts[2] ~ /^[[:xdigit:]]+$/) print parts[1], parts[2]
    }
' Cargo.lock | sort -u)
