#!/usr/bin/env bash
# No publication-branch code is checked out. Only catalog.json crosses jobs.
set -euo pipefail
ref=refs/heads/claude-release-list
dir=${RUNNER_TEMP:?}
case "$1" in
  read)
    if git ls-remote --exit-code origin "$ref" > /dev/null; then
      git fetch --no-tags --depth=1 origin "$ref"
      git rev-parse --verify 'FETCH_HEAD^{commit}' > "$dir/parent"
      test "$(git cat-file -t FETCH_HEAD:catalog.json)" = blob
      test "$(git cat-file -s FETCH_HEAD:catalog.json)" -le 32768
      git show FETCH_HEAD:catalog.json > "$dir/previous.json"
      echo "$dir/previous.json" > "$dir/source"
    elif [[ $? == 2 && ${BOOTSTRAP:-} == true ]]; then
      echo - > "$dir/source"
    else
      echo 'Missing or inaccessible Claude publication history' >&2
      exit 1
    fi
    ;;
  publish)
    [[ -f "$dir/new.json" ]] || exit 0
    set --
    if [[ -f "$dir/parent" ]]; then set -- -p "$(cat "$dir/parent")"; fi
    blob=$(git hash-object -w "$dir/new.json")
    tree=$(printf '100644 blob %s\tcatalog.json\n' "$blob" | git mktree)
    commit=$(git -c 'user.name=github-actions[bot]' \
      -c 'user.email=41898282+github-actions[bot]@users.noreply.github.com' \
      commit-tree "$tree" "$@" -m 'Update verified Claude releases')
    git push origin "$commit:$ref"
    ;;
  *) exit 2 ;;
esac
