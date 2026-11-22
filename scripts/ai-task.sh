#!/usr/bin/env bash
# Task loop for Own Domains.
#
# Mechanical, repeatable steps only. The agent/user decides scope and wording;
# this script runs the fixed commands and surfaces state.
#
# Usage:
#   scripts/ai-task.sh verify            # full check: lint, typecheck, test, build, cargo test
#   scripts/ai-task.sh verify:web        # lint, typecheck, test, build
#   scripts/ai-task.sh verify:native     # cargo test --workspace
#   scripts/ai-task.sh verify:sidecars   # verify pinned CoreDNS/Caddy digests
#   scripts/ai-task.sh status            # branch, divergence, working tree
#   scripts/ai-task.sh stage <path>...   # stage only the given paths
#   scripts/ai-task.sh commit <msg> [path...]  # stage paths (if given) and commit
#   scripts/ai-task.sh cleanup [--yes]   # list/delete merged local branches
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

say() { printf '\n==> %s\n' "$*"; }
die() { printf 'error: %s\n' "$*" >&2; exit 1; }

cmd_verify_web() {
  say "lint"
  pnpm run lint
  say "typecheck"
  pnpm run typecheck
  say "test"
  pnpm test
  say "build"
  pnpm run build
}

cmd_verify_native() {
  say "cargo test --workspace"
  pnpm run test:native-daemon
}

cmd_verify() {
  cmd_verify_web
  cmd_verify_native
}

cmd_verify_sidecars() {
  say "verify pinned sidecar digests"
  pnpm run sidecars:fetch -- --verify-only
}

cmd_status() {
  say "branch"
  git status -sb
  say "divergence from upstream"
  git fetch --all --prune --quiet || true
  git for-each-ref --format='%(refname:short) %(upstream:short) []' refs/heads \
    | while read -r branch upstream _; do
        [ -n "$upstream" ] || continue
        counts="$(git rev-list --left-right --count "$branch...$upstream" 2>/dev/null || true)"
        [ -n "$counts" ] || continue
        behind="$(printf '%s' "$counts" | awk '{print $2}')"
        ahead="$(printf '%s' "$counts" | awk '{print $1}')"
        [ "$ahead$behind" = "00" ] || printf '  %s: ahead %s, behind %s\n' "$branch" "$ahead" "$behind"
      done
  say "working tree"
  git status --short
}

cmd_stage() {
  [ "$#" -gt 0 ] || die "stage needs at least one path"
  git add -- "$@"
  say "staged"
  git diff --cached --stat
}

cmd_commit() {
  [ "$#" -gt 0 ] || die "commit needs a message, e.g. 'feat: add x'"
  local message="$1"; shift
  if [ "$#" -gt 0 ]; then
    git add -- "$@"
  fi
  if git diff --cached --quiet; then
    die "nothing staged; pass paths or run: scripts/ai-task.sh stage <path>..."
  fi
  say "staged changes"
  git diff --cached --stat
  git commit -m "$message"
}

cmd_cleanup() {
  local confirm="no"
  [ "${1:-}" = "--yes" ] && confirm="yes"
  git fetch --all --prune --quiet
  local current
  current="$(git branch --show-current)"
  local merged=()
  while IFS= read -r branch; do
    [ -n "$branch" ] && merged+=("$branch")
  done < <(git branch --merged main \
    | sed 's/^..//' \
    | grep -vxE 'main|master' \
    | grep -vx "$current" || true)
  if [ "${#merged[@]}" -eq 0 ]; then
    say "no merged local branches to clean up"
    return 0
  fi
  say "merged local branches"
  printf '  %s\n' "${merged[@]}"
  if [ "$confirm" != "yes" ]; then
    printf '\nRe-run with --yes to delete these branches.\n'
    return 0
  fi
  printf '%s\n' "${merged[@]}" | xargs -r git branch -d
}

action="${1:-verify}"
shift || true
case "$action" in
  verify)           cmd_verify "$@" ;;
  verify:web)       cmd_verify_web "$@" ;;
  verify:native)    cmd_verify_native "$@" ;;
  verify:sidecars)  cmd_verify_sidecars "$@" ;;
  status)           cmd_status "$@" ;;
  stage)            cmd_stage "$@" ;;
  commit)           cmd_commit "$@" ;;
  cleanup)          cmd_cleanup "$@" ;;
  -h|--help|help)
    awk 'NR>1 && /^#/ {sub(/^# ?/,""); print; next} NR>1 {exit}' "$0"
    ;;
  *)
    die "unknown action '$action' (try --help)"
    ;;
esac
