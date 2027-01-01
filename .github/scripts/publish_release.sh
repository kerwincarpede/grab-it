#!/usr/bin/env bash
set -eu

release="repos/$GITHUB_REPOSITORY/releases/$RELEASE_ID"

upload_manifest() {
  local ids id
  ids=$(gh api --paginate "$release/assets" --jq '.[] | select(.name == "latest.json") | .id') || return 1
  for id in $ids; do
    gh api -X DELETE "repos/$GITHUB_REPOSITORY/releases/assets/$id" || return 1
  done
  curl --fail-with-body -sS -X POST \
    -H "Authorization: Bearer $GH_TOKEN" \
    -H "Content-Type: application/json" \
    --data-binary @latest.json \
    "https://uploads.github.com/$release/assets?name=latest.json" \
    > /dev/null
}

publish() {
  [[ $(gh api "$release" --jq .draft) != false ]] || return 0
  gh api -X PATCH "$release" \
    -F draft=false -F prerelease=true -f make_latest=false -f name="$NAME" -F body=@release-notes.md \
    --jq '"Published \(.tag_name) as \(.name): \(.html_url)"'
}

three_times() {
  local attempt
  for attempt in 1 2 3; do
    if "$@"; then
      return
    fi
    if [[ $attempt -lt 3 ]]; then
      echo "::warning::$1 failed (try $attempt of 3); trying again in 20 seconds."
      sleep 20
    fi
  done
  echo "::error::$1 failed three times."
  return 1
}

if [[ $(gh api "$release" --jq .draft) == false ]]; then
  echo "This release is already published."
  exit 0
fi
three_times upload_manifest
three_times publish
