#!/usr/bin/env bash
#
# Smoke-test a loaded Shprotify image with and without the Web client.

set -euo pipefail

#######################################
# Remove the test container and its anonymous volumes on exit.
# Globals:
#   DOCKER_BIN
# Arguments:
#   Container ID.
#   Exit status of the checks.
# Outputs:
#   Writes container logs to stderr on failure.
#######################################
cleanup() {
  local container="$1"
  local status="$2"

  if ((status != 0)); then
    "${DOCKER_BIN}" logs "${container}" >&2 || true
  fi
  "${DOCKER_BIN}" rm --force --volumes "${container}" >/dev/null
}

#######################################
# Wait for the API behind the published port to report a healthy server.
# Arguments:
#   Server base URL.
# Outputs:
#   Writes a diagnostic to stderr if the server does not become ready.
# Returns:
#   0 when healthy, 1 otherwise.
#######################################
wait_for_server() {
  local url="$1"

  # Docker can accept connections before the server starts listening.
  if ! curl -fs --max-time 2 --retry 15 --retry-all-errors --retry-delay 1 \
    "${url}/api/v1/health" | jq -e '.status == "ok"' >/dev/null; then
    echo "Health check failed for ${url}" >&2
    return 1
  fi
}

#######################################
# Check browser navigation and the JSON fallback for missing resources.
# Arguments:
#   Full URL.
#   Expected HTTP status (200 for the Web shell or 404 for a JSON error).
# Outputs:
#   Prints the URL and actual status. Writes mismatches to stderr.
# Returns:
#   0 for the expected status and body, nonzero otherwise.
#######################################
check_route() {
  local url="$1"
  local expected="$2"
  local response status body

  response=$(curl -sS --max-time 5 -H 'Accept: text/html' \
    -w $'\n%{http_code}' "${url}")
  status=${response##*$'\n'}
  body=${response%$'\n'*}
  echo "GET ${url} -> ${status}"

  if [[ "${status}" != "${expected}" ]]; then
    echo "Expected HTTP ${expected} for ${url}" >&2
    return 1
  fi
  if [[ "${expected}" == 200 ]]; then
    [[ "${body}" == *'<title>Shprotify</title>'* ]]
  else
    jq -e '.error.code == "not_found"' <<<"${body}" >/dev/null
  fi
}

#######################################
# Check project links and the Git revision of images built in CI.
# Globals:
#   DOCKER_BIN
#   GITHUB_SHA (optional, set by GitHub Actions)
# Arguments:
#   Local image reference.
# Returns:
#   0 for valid image metadata, nonzero otherwise.
#######################################
check_metadata() {
  local image="$1"

  "${DOCKER_BIN}" image inspect --format '{{json .Config.Labels}}' "${image}" |
    jq -e --arg revision "${GITHUB_SHA:-}" '
      (."org.opencontainers.image.url" | startswith("https://")) and
      (."org.opencontainers.image.documentation" | startswith("https://")) and
      ($revision == "" or ."org.opencontainers.image.revision" == $revision)
    ' >/dev/null || {
      echo "Invalid project links or revision for ${image}" >&2
      return 1
    }
}

#######################################
# Run one isolated container and verify its API, Web routes and shutdown.
# Globals:
#   DOCKER_BIN
# Arguments:
#   Local image reference.
#   Mode (web or headless).
# Outputs:
#   Prints the selected mode, server version and HTTP checks.
# Returns:
#   0 if all checks pass and the server exits cleanly, nonzero otherwise.
#######################################
check_mode() (
  local image="$1"
  local mode="$2"
  local -a options=()
  local page_status=200
  local container address url

  if [[ "${mode}" == headless ]]; then
    options=(--env SHPROTIFY_WEB__ENABLED=false)
    page_status=404
  fi

  echo "Testing ${image} (${mode})"
  container=$("${DOCKER_BIN}" run --pull=never --detach \
    --publish 127.0.0.1::3000 "${options[@]}" "${image}")
  trap 'cleanup "${container}" "$?"' EXIT

  address=$("${DOCKER_BIN}" port "${container}" 3000/tcp)
  url="http://${address}"
  wait_for_server "${url}"
  "${DOCKER_BIN}" exec "${container}" shprotify --version
  "${DOCKER_BIN}" exec "${container}" id
  "${DOCKER_BIN}" exec "${container}" ls -ld /music /data
  "${DOCKER_BIN}" exec "${container}" head -c 1 /etc/passwd >/dev/null
  check_route "${url}/" "${page_status}"
  check_route "${url}/releases" "${page_status}"
  check_route "${url}/api/v1/missing" 404

  "${DOCKER_BIN}" stop --timeout 15 "${container}" >/dev/null
  [[ $("${DOCKER_BIN}" wait "${container}") == 0 ]]
)

#######################################
# Test both modes of the same image without pulling from a registry.
# Globals:
#   Sets DOCKER_BIN to the Docker executable on PATH.
# Arguments:
#   Local image reference, including its version tag.
# Outputs:
#   Prints check results to stdout and diagnostics to stderr.
# Returns:
#   0 on success, 2 for invalid usage, nonzero on failure.
#######################################
main() {
  if (($# != 1)); then
    echo "Usage: ${0##*/} IMAGE:TAG" >&2
    return 2
  fi
  DOCKER_BIN=$(type -P docker) || {
    echo 'Docker CLI not found on PATH' >&2
    return 1
  }
  readonly DOCKER_BIN

  check_metadata "$1"
  check_mode "$1" web
  check_mode "$1" headless
}

main "$@"
