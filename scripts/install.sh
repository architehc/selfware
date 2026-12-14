#!/usr/bin/env bash
set -euo pipefail

# Day-0 cross-OS binary installer for Selfware (Linux & macOS).
# Compatible with macOS default /bin/bash 3.2.57+ and POSIX userlands.

DEFAULT_REPO="architehc/selfware"
DEFAULT_API_URL="https://api.github.com"

REPO="${SELFWARE_REPO:-$DEFAULT_REPO}"
VERSION="${SELFWARE_VERSION:-latest}"
INSTALL_DIR="${SELFWARE_INSTALL_DIR:-$HOME/.local/share/selfware}"
BIN_DIR="${SELFWARE_BIN_DIR:-$HOME/.local/bin}"
CHECKSUMS_URL="${SELFWARE_CHECKSUMS_URL:-}"
EXPECTED_SHA256="${SELFWARE_SHA256:-}"
BASE_URL="${SELFWARE_BASE_URL:-}"
API_URL="${SELFWARE_API_URL:-$DEFAULT_API_URL}"
API_URL_EXPLICIT=0
if [ -n "${SELFWARE_API_URL:-}" ]; then
  API_URL_EXPLICIT=1
fi
DRY_RUN=0
NO_MODIFY_PATH=0
ALLOW_UNVERIFIED=0

usage() {
  cat <<'EOF'
Usage: install.sh [OPTIONS]

Day-0 binary installer for Selfware (Linux & macOS).
Verifies archive SHA-256 before extraction and preserves the bundled
bin/llama-server runtime and models/ weights beside the selfware binary.

Options:
  --version <TAG|latest>     Release tag (e.g. v0.9.18) or 'latest'
                             (env: SELFWARE_VERSION, default: latest)
  --install-dir <DIR>        Bundle installation directory
                             (env: SELFWARE_INSTALL_DIR, default: ~/.local/share/selfware)
  --bin-dir <DIR>            Directory for 'selfware' exec wrapper
                             (env: SELFWARE_BIN_DIR, default: ~/.local/bin)
  --sha256 <HEX>             Expected 64-char hex SHA-256 digest (highest precedence)
                             (env: SELFWARE_SHA256)
  --checksums-url <URL>      URL to SHA256SUMS or .sha256 manifest
  --checksum-url <URL>       Alias for --checksums-url
                             (env: SELFWARE_CHECKSUMS_URL)
  --base-url <URL>           Direct release asset base URL (<base-url>/<asset>)
                             for mirrors or local HTTP testing
                             (env: SELFWARE_BASE_URL)
  --api-url <URL>            GitHub Releases API base URL
                             (env: SELFWARE_API_URL, default: https://api.github.com)
  --dry-run                  Print resolved target, URLs, and paths without downloading
  --no-modify-path           Do not modify shell profile files (installer never edits profiles)
  --allow-unverified         Allow install ONLY when no checksum source exists
                             (a mismatched checksum ALWAYS fails closed)
  -h, --help                 Show this help message and exit
EOF
}

err() {
  printf 'Error: %s\n' "$*" >&2
}

warn() {
  printf 'Warning: %s\n' "$*" >&2
}

to_lower() {
  printf '%s' "$1" | tr '[:upper:]' '[:lower:]'
}

strip_trailing_slash() {
  local val="$1"
  while [ "${val%/}" != "$val" ]; do
    val="${val%/}"
  done
  printf '%s' "$val"
}

is_valid_sha256() {
  local val
  val="$(to_lower "$1")"
  printf '%s' "$val" | grep -Eq '^[0-9a-f]{64}$'
}

require_cmd() {
  if ! command -v "$1" >/dev/null 2>&1; then
    err "Required command not found: $1"
    exit 1
  fi
}

compute_sha256() {
  local file="$1"
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$file" | awk '{print $1}' | tr '[:upper:]' '[:lower:]'
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$file" | awk '{print $1}' | tr '[:upper:]' '[:lower:]'
  else
    err "Neither 'sha256sum' nor 'shasum' is available to verify SHA-256 checksums."
    exit 1
  fi
}

parse_checksum_file() {
  local checksum_file="$1"
  local asset_name="$2"
  local allow_bare="${3:-0}"
  local line=""
  local hash=""
  local fname=""
  local base_fname=""
  local line_count=0
  local bare_hash=""

  while IFS= read -r line || [ -n "$line" ]; do
    line="$(printf '%s' "$line" | tr -d '\r')"
    case "$line" in
      ""|\#*)
        continue
        ;;
    esac
    line_count=$((line_count + 1))

    # Standard format: <64-hex>  <filename> or <64-hex> *<filename>
    if printf '%s' "$line" | grep -Eq '^[0-9A-Fa-f]{64}[[:space:]]+'; then
      hash="$(printf '%s' "$line" | awk '{print $1}')"
      fname="$(printf '%s' "$line" | sed -E 's/^[0-9A-Fa-f]{64}[[:space:]]+\*?//')"
      base_fname="${fname##*/}"
      if [ "$fname" = "$asset_name" ] || [ "$base_fname" = "$asset_name" ]; then
        to_lower "$hash"
        return 0
      fi
    elif printf '%s' "$line" | grep -Eq '^[[:space:]]*[0-9A-Fa-f]{64}[[:space:]]*$'; then
      bare_hash="$(printf '%s' "$line" | tr -d '[:space:]')"
    fi
  done < "$checksum_file"

  if [ "$allow_bare" = "1" ] && [ "$line_count" -eq 1 ] && [ -n "$bare_hash" ]; then
    to_lower "$bare_hash"
    return 0
  fi

  return 1
}

parse_release_json() {
  local json_file="$1"
  local asset_name="$2"

  if command -v python3 >/dev/null 2>&1; then
    python3 - "$json_file" "$asset_name" <<'PY'
import json
import sys

json_path = sys.argv[1]
asset_name = sys.argv[2]
with open(json_path, "r", encoding="utf-8") as fh:
    data = json.load(fh)

tag = data.get("tag_name") or ""
url = ""
digest = ""
for item in data.get("assets") or []:
    if item.get("name") == asset_name:
        url = item.get("browser_download_url") or ""
        raw_digest = item.get("digest") or ""
        if isinstance(raw_digest, str) and raw_digest.lower().startswith("sha256:"):
            digest = raw_digest.split(":", 1)[1].strip().lower()
        break

sys.stdout.write(f"TAG={tag}\nURL={url}\nDIGEST={digest}\n")
PY
    return $?
  fi

  # POSIX/awk fallback when python3 is unavailable (brace-depth-aware JSON scanner)
  awk -v asset="$asset_name" '
    {
      raw = raw $0 "\n"
    }
    END {
      len = length(raw)
      pos = 1
      obj_depth = 0
      arr_depth = 0
      in_assets_array = 0
      assets_arr_depth = 0
      in_asset_obj = 0
      after_colon = 0
      last_key = ""

      tag = ""
      url = ""
      digest = ""
      found_asset = 0

      cur_name = ""
      cur_url = ""
      cur_digest = ""

      while (pos <= len) {
        c = substr(raw, pos, 1)

        if (c == " " || c == "\t" || c == "\n" || c == "\r") {
          pos++
          continue
        }

        if (c == "\"") {
          j = pos + 1
          chunk_start = j
          str = ""
          while (j <= len) {
            ch = substr(raw, j, 1)
            if (ch == "\\") {
              if (j > chunk_start) {
                str = str substr(raw, chunk_start, j - chunk_start)
              }
              j++
              if (j <= len) {
                esc = substr(raw, j, 1)
                if (esc == "\"" || esc == "\\" || esc == "/") {
                  str = str esc
                } else if (esc == "n") {
                  str = str "\n"
                } else if (esc == "r") {
                  str = str "\r"
                } else if (esc == "t") {
                  str = str "\t"
                } else {
                  str = str "\\" esc
                }
              }
              j++
              chunk_start = j
            } else if (ch == "\"") {
              if (j > chunk_start) {
                str = str substr(raw, chunk_start, j - chunk_start)
              }
              break
            } else {
              j++
            }
          }
          pos = j + 1

          # Peek past whitespace to distinguish object keys ("key":) from string values
          k = pos
          while (k <= len) {
            nc = substr(raw, k, 1)
            if (nc != " " && nc != "\t" && nc != "\n" && nc != "\r") {
              break
            }
            k++
          }
          if (k <= len && substr(raw, k, 1) == ":") {
            last_key = str
            after_colon = 0
          } else {
            if (after_colon == 1) {
              if (obj_depth == 1 && !in_assets_array && last_key == "tag_name" && tag == "") {
                tag = str
              } else if (in_asset_obj && obj_depth == 2 && arr_depth == assets_arr_depth) {
                if (last_key == "name") {
                  cur_name = str
                } else if (last_key == "browser_download_url") {
                  cur_url = str
                } else if (last_key == "digest") {
                  cur_digest = str
                }
              }
            }
            after_colon = 0
          }
          continue
        }

        if (c == ":") {
          after_colon = 1
          pos++
          continue
        }

        if (c == "[") {
          arr_depth++
          if (after_colon == 1 && obj_depth == 1 && last_key == "assets" && !in_assets_array) {
            in_assets_array = 1
            assets_arr_depth = arr_depth
          }
          after_colon = 0
          pos++
          continue
        }

        if (c == "]") {
          if (in_assets_array && arr_depth == assets_arr_depth) {
            in_assets_array = 0
            assets_arr_depth = 0
          }
          arr_depth--
          after_colon = 0
          pos++
          continue
        }

        if (c == "{") {
          obj_depth++
          if (in_assets_array && arr_depth == assets_arr_depth && obj_depth == 2) {
            in_asset_obj = 1
            cur_name = ""
            cur_url = ""
            cur_digest = ""
          }
          after_colon = 0
          pos++
          continue
        }

        if (c == "}") {
          if (in_asset_obj && obj_depth == 2 && arr_depth == assets_arr_depth) {
            if (!found_asset && cur_name == asset) {
              url = cur_url
              ld = tolower(cur_digest)
              if (substr(ld, 1, 7) == "sha256:") {
                d = substr(ld, 8)
                gsub(/[ \t\r\n]/, "", d)
                if (length(d) == 64 && d ~ /^[0-9a-f]+$/) {
                  digest = d
                }
              }
              found_asset = 1
            }
            in_asset_obj = 0
          }
          obj_depth--
          after_colon = 0
          pos++
          continue
        }

        if (c == ",") {
          after_colon = 0
          pos++
          continue
        }

        # Scalar literal (number, true, false, null)
        while (pos <= len) {
          sc = substr(raw, pos, 1)
          if (sc == " " || sc == "\t" || sc == "\n" || sc == "\r" || sc == "," || sc == "}" || sc == "]") {
            break
          }
          pos++
        }
        after_colon = 0
      }

      printf "TAG=%s\nURL=%s\nDIGEST=%s\n", tag, url, digest
    }
  ' "$json_file"
}

sh_single_quote() {
  printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --version)
      [ "$#" -ge 2 ] || { err "--version requires a value"; exit 1; }
      VERSION="$2"
      shift 2
      ;;
    --version=*)
      VERSION="${1#*=}"
      shift
      ;;
    --install-dir)
      [ "$#" -ge 2 ] || { err "--install-dir requires a value"; exit 1; }
      INSTALL_DIR="$2"
      shift 2
      ;;
    --install-dir=*)
      INSTALL_DIR="${1#*=}"
      shift
      ;;
    --bin-dir)
      [ "$#" -ge 2 ] || { err "--bin-dir requires a value"; exit 1; }
      BIN_DIR="$2"
      shift 2
      ;;
    --bin-dir=*)
      BIN_DIR="${1#*=}"
      shift
      ;;
    --checksums-url|--checksum-url)
      [ "$#" -ge 2 ] || { err "$1 requires a value"; exit 1; }
      CHECKSUMS_URL="$2"
      shift 2
      ;;
    --checksums-url=*|--checksum-url=*)
      CHECKSUMS_URL="${1#*=}"
      shift
      ;;
    --sha256)
      [ "$#" -ge 2 ] || { err "--sha256 requires a value"; exit 1; }
      EXPECTED_SHA256="$2"
      shift 2
      ;;
    --sha256=*)
      EXPECTED_SHA256="${1#*=}"
      shift
      ;;
    --base-url)
      [ "$#" -ge 2 ] || { err "--base-url requires a value"; exit 1; }
      BASE_URL="$2"
      shift 2
      ;;
    --base-url=*)
      BASE_URL="${1#*=}"
      shift
      ;;
    --api-url)
      [ "$#" -ge 2 ] || { err "--api-url requires a value"; exit 1; }
      API_URL="$2"
      API_URL_EXPLICIT=1
      shift 2
      ;;
    --api-url=*)
      API_URL="${1#*=}"
      API_URL_EXPLICIT=1
      shift
      ;;
    --dry-run)
      DRY_RUN=1
      shift
      ;;
    --no-modify-path)
      NO_MODIFY_PATH=1
      shift
      ;;
    --allow-unverified)
      ALLOW_UNVERIFIED=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      err "Unknown option: $1"
      usage >&2
      exit 1
      ;;
  esac
done

BASE_URL="$(strip_trailing_slash "$BASE_URL")"
API_URL="$(strip_trailing_slash "$API_URL")"

if [ -n "$EXPECTED_SHA256" ]; then
  EXPECTED_SHA256="$(to_lower "$EXPECTED_SHA256")"
  if ! is_valid_sha256 "$EXPECTED_SHA256"; then
    err "Invalid --sha256 value (expected 64 hex characters): $EXPECTED_SHA256"
    exit 1
  fi
fi

RAW_OS="$(uname -s)"
RAW_ARCH="$(uname -m)"

case "${RAW_OS}:${RAW_ARCH}" in
  Linux:x86_64|Linux:amd64)
    TARGET_OS="linux"
    TARGET_ARCH="x86_64"
    ARCHIVE_EXT="tar.gz"
    ASSET="selfware-linux-x86_64.tar.gz"
    ;;
  Linux:aarch64|Linux:arm64)
    TARGET_OS="linux"
    TARGET_ARCH="aarch64"
    ARCHIVE_EXT="tar.gz"
    ASSET="selfware-linux-aarch64.tar.gz"
    ;;
  Darwin:arm64|Darwin:aarch64)
    TARGET_OS="macos"
    TARGET_ARCH="aarch64"
    ARCHIVE_EXT="zip"
    ASSET="selfware-macos-aarch64.zip"
    ;;
  Darwin:x86_64)
    TARGET_OS="macos"
    TARGET_ARCH="x86_64"
    ARCHIVE_EXT="zip"
    ASSET="selfware-macos-x86_64.zip"
    ;;
  *)
    err "Unsupported OS/architecture: ${RAW_OS}/${RAW_ARCH}. Supported targets: Linux (x86_64, aarch64) and macOS (arm64/aarch64, x86_64)."
    exit 1
    ;;
esac

if [ -n "$BASE_URL" ]; then
  RELEASE_BASE="$BASE_URL"
  ASSET_URL="${BASE_URL}/${ASSET}"
elif [ "$VERSION" = "latest" ]; then
  RELEASE_BASE="https://github.com/${REPO}/releases/latest/download"
  ASSET_URL="${RELEASE_BASE}/${ASSET}"
else
  RELEASE_BASE="https://github.com/${REPO}/releases/download/${VERSION}"
  ASSET_URL="${RELEASE_BASE}/${ASSET}"
fi

if [ "$DRY_RUN" -eq 1 ]; then
  if [ -n "$EXPECTED_SHA256" ]; then
    CHECKSUM_SOURCE="explicit --sha256 (${EXPECTED_SHA256})"
  elif [ -n "$CHECKSUMS_URL" ]; then
    CHECKSUM_SOURCE="explicit --checksums-url (${CHECKSUMS_URL})"
  else
    CHECKSUM_SOURCE="auto (${ASSET_URL}.sha256 -> ${RELEASE_BASE}/SHA256SUMS -> ${API_URL}/repos/${REPO}/releases/...)"
  fi

  printf 'Selfware Day-0 Installer (dry-run)\n'
  printf '  OS:              %s (%s)\n' "$TARGET_OS" "$RAW_OS"
  printf '  Arch:            %s (%s)\n' "$TARGET_ARCH" "$RAW_ARCH"
  printf '  Repo:            %s\n' "$REPO"
  printf '  Version:         %s\n' "$VERSION"
  printf '  Asset:           %s\n' "$ASSET"
  printf '  Download URL:    %s\n' "$ASSET_URL"
  printf '  Checksum source: %s\n' "$CHECKSUM_SOURCE"
  printf '  Install dir:     %s\n' "$INSTALL_DIR"
  printf '  Bin dir:         %s\n' "$BIN_DIR"
  printf '  No modify PATH:  %s\n' "$NO_MODIFY_PATH"
  exit 0
fi

require_cmd curl
if [ "$ARCHIVE_EXT" = "tar.gz" ]; then
  require_cmd tar
else
  require_cmd unzip
fi
if ! command -v sha256sum >/dev/null 2>&1 && ! command -v shasum >/dev/null 2>&1; then
  err "Neither 'sha256sum' nor 'shasum' is available; cannot verify archive SHA-256."
  exit 1
fi

TMP_DIR="$(mktemp -d)"
BACKUP_DIR=""
BACKUP_MANIFEST=""
CREATED_MANIFEST=""
WRAPPER_PATH=""
WRAPPER_BACKUP=""
WRAPPER_HAD_EXISTING=0
WRAPPER_TOUCHED=0
chmod_nosymlink_tree() {
  local root="$1"
  if [ -L "$root" ] || [ ! -e "$root" ]; then
    return 0
  fi
  if [ -d "$root" ]; then
    find "$root" -type d ! -type l -exec chmod u+rwx {} + 2>/dev/null || true
    find "$root" -type f ! -type l -exec chmod u+rw {} + 2>/dev/null || true
  elif [ -f "$root" ]; then
    chmod u+rw "$root" 2>/dev/null || true
  fi
}

INSTALL_OK=0
cleanup() {
  local exit_code=$?
  set +e
  local restore_failed=0
  if [ "$INSTALL_OK" -eq 0 ] && [ -n "$BACKUP_DIR" ] && [ -d "$BACKUP_DIR" ]; then
    if [ -n "$CREATED_MANIFEST" ] && [ -f "$CREATED_MANIFEST" ]; then
      local created_rel created_path
      while IFS= read -r created_rel || [ -n "$created_rel" ]; do
        [ -n "$created_rel" ] || continue
        created_path="${INSTALL_DIR}/${created_rel}"
        if [ -L "$created_path" ]; then
          rm -f "$created_path" 2>/dev/null || true
        elif [ -e "$created_path" ]; then
          chmod_nosymlink_tree "$created_path"
          rm -rf "$created_path" 2>/dev/null || true
        fi
      done < "$CREATED_MANIFEST"
    fi

    if [ -n "$BACKUP_MANIFEST" ] && [ -f "$BACKUP_MANIFEST" ]; then
      local rel_entry backup_item restore_target restore_parent
      while IFS= read -r rel_entry || [ -n "$rel_entry" ]; do
        [ -n "$rel_entry" ] || continue
        backup_item="${BACKUP_DIR}/${rel_entry}"
        restore_target="${INSTALL_DIR}/${rel_entry}"
        if [ ! -e "$backup_item" ] && [ ! -L "$backup_item" ]; then
          restore_failed=1
          continue
        fi
        restore_parent="$(dirname "$restore_target")"
        if [ ! -d "$restore_parent" ]; then
          if ! mkdir -p "$restore_parent" 2>/dev/null; then
            restore_failed=1
            continue
          fi
        fi
        if [ -L "$restore_target" ]; then
          if ! rm -f "$restore_target" 2>/dev/null; then
            restore_failed=1
            continue
          fi
        elif [ -e "$restore_target" ]; then
          chmod_nosymlink_tree "$restore_target"
          if ! rm -rf "$restore_target" 2>/dev/null; then
            restore_failed=1
            continue
          fi
        fi
        if [ -e "$restore_target" ] || [ -L "$restore_target" ]; then
          restore_failed=1
          continue
        fi
        if ! mv "$backup_item" "$restore_target" 2>/dev/null; then
          if ! cp -Rp "$backup_item" "$restore_target" 2>/dev/null; then
            restore_failed=1
            continue
          fi
        fi
        if [ ! -e "$restore_target" ] && [ ! -L "$restore_target" ]; then
          restore_failed=1
        fi
      done < "$BACKUP_MANIFEST"
    else
      if ! cp -Rp "$BACKUP_DIR"/. "$INSTALL_DIR"/ 2>/dev/null; then
        restore_failed=1
      fi
    fi

    if [ "$WRAPPER_TOUCHED" -eq 1 ] && [ -n "$WRAPPER_PATH" ]; then
      rm -f "$WRAPPER_PATH" 2>/dev/null || true
      if [ "$WRAPPER_HAD_EXISTING" -eq 1 ] && { [ -e "$WRAPPER_BACKUP" ] || [ -L "$WRAPPER_BACKUP" ]; }; then
        mv "$WRAPPER_BACKUP" "$WRAPPER_PATH" 2>/dev/null || cp -Rp "$WRAPPER_BACKUP" "$WRAPPER_PATH" 2>/dev/null || true
      fi
    fi

    if [ "$restore_failed" -ne 0 ]; then
      err "FATAL: Rollback failed while restoring previous installation into '${INSTALL_DIR}'."
      err "Preserving backup directory untouched at: ${BACKUP_DIR}"
      if [ -n "$TMP_DIR" ] && [ -d "$TMP_DIR" ]; then
        rm -rf "$TMP_DIR" 2>/dev/null || true
      fi
      exit 1
    fi
  fi

  if [ -n "$BACKUP_DIR" ] && [ -d "$BACKUP_DIR" ] && [ "$restore_failed" -eq 0 ]; then
    chmod_nosymlink_tree "$BACKUP_DIR"
    rm -rf "$BACKUP_DIR" 2>/dev/null || true
  fi
  if [ -n "$TMP_DIR" ] && [ -d "$TMP_DIR" ]; then
    rm -rf "$TMP_DIR" 2>/dev/null || true
  fi
  exit "$exit_code"
}
trap cleanup EXIT

API_JSON_FILE="$TMP_DIR/release.json"
API_DIGEST=""
RESOLVED_TAG=""

fetch_release_api() {
  local api_endpoint
  if [ "$VERSION" = "latest" ]; then
    api_endpoint="${API_URL}/repos/${REPO}/releases/latest"
  else
    api_endpoint="${API_URL}/repos/${REPO}/releases/tags/${VERSION}"
  fi
  if curl -fsSL -H "Accept: application/vnd.github+json" "$api_endpoint" -o "$API_JSON_FILE" 2>/dev/null; then
    local parsed_file="$TMP_DIR/release_parsed.env"
    parse_release_json "$API_JSON_FILE" "$ASSET" > "$parsed_file"
    local parsed_line key val
    while IFS= read -r parsed_line || [ -n "$parsed_line" ]; do
      key="${parsed_line%%=*}"
      val="${parsed_line#*=}"
      case "$key" in
        TAG) RESOLVED_TAG="$val" ;;
        URL)
          if [ -z "$BASE_URL" ] && [ -n "$val" ]; then
            ASSET_URL="$val"
            RELEASE_BASE="${val%/*}"
          fi
          ;;
        DIGEST)
          if [ -n "$val" ] && is_valid_sha256 "$val"; then
            API_DIGEST="$(to_lower "$val")"
          fi
          ;;
      esac
    done < "$parsed_file"
    if [ -z "$BASE_URL" ] && [ "$VERSION" = "latest" ] && [ -n "$RESOLVED_TAG" ] && [ "$ASSET_URL" = "https://github.com/${REPO}/releases/latest/download/${ASSET}" ]; then
      RELEASE_BASE="https://github.com/${REPO}/releases/download/${RESOLVED_TAG}"
      ASSET_URL="${RELEASE_BASE}/${ASSET}"
    fi
    return 0
  fi
  return 1
}

# If BASE_URL is not set and VERSION is latest (or we may need API digest/URL), query API first
if [ -z "$BASE_URL" ]; then
  fetch_release_api || true
fi

CHECKSUM_SOURCE=""
if [ -n "$EXPECTED_SHA256" ]; then
  CHECKSUM_SOURCE="explicit --sha256"
elif [ -n "$CHECKSUMS_URL" ]; then
  CHECKSUMS_FILE="$TMP_DIR/explicit_checksums.txt"
  if ! curl -fsSL "$CHECKSUMS_URL" -o "$CHECKSUMS_FILE"; then
    err "Failed to download checksums from --checksums-url: $CHECKSUMS_URL"
    exit 1
  fi
  allow_bare=0
  case "$CHECKSUMS_URL" in
    *.sha256) allow_bare=1 ;;
  esac
  if ! EXPECTED_SHA256="$(parse_checksum_file "$CHECKSUMS_FILE" "$ASSET" "$allow_bare")"; then
    # Fallback: allow single bare 64-hex line even if URL didn't end in .sha256
    if ! EXPECTED_SHA256="$(parse_checksum_file "$CHECKSUMS_FILE" "$ASSET" 1)"; then
      err "Could not find valid SHA-256 entry for '${ASSET}' in ${CHECKSUMS_URL}"
      exit 1
    fi
  fi
  CHECKSUM_SOURCE="explicit --checksums-url (${CHECKSUMS_URL})"
else
  # Precedence 3: Sidecar <asset_url>.sha256, then SHA256SUMS, then SHA256SUMS.txt
  SIDECAR_FILE="$TMP_DIR/sidecar.txt"
  if curl -fsSL "${ASSET_URL}.sha256" -o "$SIDECAR_FILE" 2>/dev/null; then
    if EXPECTED_SHA256="$(parse_checksum_file "$SIDECAR_FILE" "$ASSET" 1)"; then
      CHECKSUM_SOURCE="sidecar (${ASSET_URL}.sha256)"
    fi
  fi
  if [ -z "$EXPECTED_SHA256" ]; then
    for manifest_name in SHA256SUMS SHA256SUMS.txt; do
      MANIFEST_FILE="$TMP_DIR/${manifest_name}"
      if curl -fsSL "${RELEASE_BASE}/${manifest_name}" -o "$MANIFEST_FILE" 2>/dev/null; then
        if EXPECTED_SHA256="$(parse_checksum_file "$MANIFEST_FILE" "$ASSET" 0)"; then
          CHECKSUM_SOURCE="manifest (${RELEASE_BASE}/${manifest_name})"
          break
        fi
      fi
    done
  fi
  # Precedence 4: GitHub Release API assets[].digest
  if [ -z "$EXPECTED_SHA256" ]; then
    if [ -z "$API_DIGEST" ] && [ -n "$BASE_URL" ] && [ "$API_URL_EXPLICIT" -eq 1 ]; then
      fetch_release_api || true
    fi
    if [ -n "$API_DIGEST" ]; then
      EXPECTED_SHA256="$API_DIGEST"
      CHECKSUM_SOURCE="GitHub Releases API (${API_URL})"
    fi
  fi
fi

if [ -z "$EXPECTED_SHA256" ]; then
  if [ "$ALLOW_UNVERIFIED" -eq 1 ]; then
    warn "No SHA-256 checksum source found for ${ASSET}; proceeding only because --allow-unverified was passed."
  else
    err "No SHA-256 checksum found for ${ASSET} (checked --sha256, --checksums-url, sidecar/SHA256SUMS, and GitHub API digest). Refusing to install unverified archive; pass --sha256, --checksums-url, or --allow-unverified."
    exit 1
  fi
fi

ARCHIVE_PATH="$TMP_DIR/${ASSET}"
printf 'Downloading %s...\n' "$ASSET_URL"
if ! curl -fsSL "$ASSET_URL" -o "$ARCHIVE_PATH"; then
  err "Failed to download archive from: $ASSET_URL"
  exit 1
fi

ACTUAL_SHA256="$(compute_sha256 "$ARCHIVE_PATH")"
if [ -n "$EXPECTED_SHA256" ]; then
  if [ "$ACTUAL_SHA256" != "$EXPECTED_SHA256" ]; then
    err "SHA-256 checksum mismatch for ${ASSET} (source: ${CHECKSUM_SOURCE}):"
    err "  expected: ${EXPECTED_SHA256}"
    err "  actual:   ${ACTUAL_SHA256}"
    exit 1
  fi
  printf 'Verified SHA-256 (%s): %s\n' "$CHECKSUM_SOURCE" "$ACTUAL_SHA256"
fi

STAGE_DIR="$TMP_DIR/stage"
mkdir -p "$STAGE_DIR"
if [ "$ARCHIVE_EXT" = "tar.gz" ]; then
  tar -xzf "$ARCHIVE_PATH" -C "$STAGE_DIR"
else
  unzip -q "$ARCHIVE_PATH" -d "$STAGE_DIR"
fi

if [ -L "$STAGE_DIR/selfware" ] || [ -L "$STAGE_DIR/bin" ] || [ -L "$STAGE_DIR/bin/llama-server" ]; then
  err "Extracted archive contains an unsafe symbolic link for 'selfware', 'bin', or 'bin/llama-server'."
  exit 1
fi

if [ ! -f "$STAGE_DIR/selfware" ]; then
  err "Extracted archive does not contain expected 'selfware' binary at archive root."
  exit 1
fi

if [ ! -L "$STAGE_DIR/selfware" ] && [ -f "$STAGE_DIR/selfware" ]; then
  chmod 0755 "$STAGE_DIR/selfware"
fi
if [ ! -L "$STAGE_DIR/bin" ] && [ ! -L "$STAGE_DIR/bin/llama-server" ] && [ -f "$STAGE_DIR/bin/llama-server" ]; then
  chmod 0755 "$STAGE_DIR/bin/llama-server"
fi

mkdir -p "$INSTALL_DIR"
if [ ! -L "$INSTALL_DIR" ]; then
  chmod u+rwx "$INSTALL_DIR" 2>/dev/null || true
fi

# Preserve existing bundle entries in a rollback-safe backup directory before replacement,
# moving `bin` or `models` aside ONLY when the staged archive actually contains that entry,
# and ensure read-only (0444) files or symlinks in $INSTALL_DIR do not abort upgrades
# while NEVER running chmod on symlinked entries or traversing across symlinks.
HAS_STAGED_BIN=0
if [ -e "$STAGE_DIR/bin" ] || [ -L "$STAGE_DIR/bin" ]; then
  HAS_STAGED_BIN=1
fi
HAS_STAGED_MODELS=0
if [ -e "$STAGE_DIR/models" ] || [ -L "$STAGE_DIR/models" ]; then
  HAS_STAGED_MODELS=1
fi

BACKUP_DIR="${INSTALL_DIR}/.selfware-install-backup.$$"
BACKUP_MANIFEST="${TMP_DIR}/backup_manifest.lst"
CREATED_MANIFEST="${TMP_DIR}/created_manifest.lst"
: > "$BACKUP_MANIFEST"
: > "$CREATED_MANIFEST"
mkdir -p "$BACKUP_DIR"

MOVED_BIN=0
MOVED_MODELS=0
for bundle_entry in bin models selfware; do
  if [ "$bundle_entry" = "bin" ] && [ "$HAS_STAGED_BIN" -eq 0 ]; then
    continue
  fi
  if [ "$bundle_entry" = "models" ] && [ "$HAS_STAGED_MODELS" -eq 0 ]; then
    continue
  fi
  existing_entry="${INSTALL_DIR}/${bundle_entry}"
  if [ -L "$existing_entry" ]; then
    mv "$existing_entry" "${BACKUP_DIR}/${bundle_entry}"
    printf '%s\n' "$bundle_entry" >> "$BACKUP_MANIFEST"
    if [ "$bundle_entry" = "bin" ]; then MOVED_BIN=1; fi
    if [ "$bundle_entry" = "models" ]; then MOVED_MODELS=1; fi
  elif [ -e "$existing_entry" ]; then
    chmod_nosymlink_tree "$existing_entry"
    mv "$existing_entry" "${BACKUP_DIR}/${bundle_entry}"
    printf '%s\n' "$bundle_entry" >> "$BACKUP_MANIFEST"
    if [ "$bundle_entry" = "bin" ]; then MOVED_BIN=1; fi
    if [ "$bundle_entry" = "models" ]; then MOVED_MODELS=1; fi
  else
    printf '%s\n' "$bundle_entry" >> "$CREATED_MANIFEST"
  fi
done

while IFS= read -r rel_entry; do
  rel_entry="${rel_entry#./}"
  [ -n "$rel_entry" ] || continue
  case "$rel_entry" in
    selfware|bin|bin/*|models|models/*)
      continue
      ;;
  esac
  target_entry="${INSTALL_DIR}/${rel_entry}"
  if [ -d "$STAGE_DIR/$rel_entry" ] && [ ! -L "$STAGE_DIR/$rel_entry" ]; then
    if [ -L "$target_entry" ]; then
      mkdir -p "${BACKUP_DIR}/$(dirname "$rel_entry")"
      mv "$target_entry" "${BACKUP_DIR}/${rel_entry}"
      printf '%s\n' "$rel_entry" >> "$BACKUP_MANIFEST"
    elif [ -d "$target_entry" ]; then
      chmod u+rwx "$target_entry" 2>/dev/null || true
    else
      printf '%s\n' "$rel_entry" >> "$CREATED_MANIFEST"
    fi
  elif [ -L "$target_entry" ]; then
    mkdir -p "${BACKUP_DIR}/$(dirname "$rel_entry")"
    mv "$target_entry" "${BACKUP_DIR}/${rel_entry}"
    printf '%s\n' "$rel_entry" >> "$BACKUP_MANIFEST"
  elif [ -e "$target_entry" ]; then
    mkdir -p "${BACKUP_DIR}/$(dirname "$rel_entry")"
    chmod_nosymlink_tree "$target_entry"
    mv "$target_entry" "${BACKUP_DIR}/${rel_entry}"
    printf '%s\n' "$rel_entry" >> "$BACKUP_MANIFEST"
  else
    printf '%s\n' "$rel_entry" >> "$CREATED_MANIFEST"
  fi
done <<EOF
$(cd "$STAGE_DIR" && find . -mindepth 1)
EOF

cp -R "$STAGE_DIR"/. "$INSTALL_DIR"/
if [ ! -L "$INSTALL_DIR/selfware" ]; then
  chmod 0755 "$INSTALL_DIR/selfware"
fi
if [ -f "$INSTALL_DIR/bin/llama-server" ] && [ ! -L "$INSTALL_DIR/bin/llama-server" ]; then
  chmod 0755 "$INSTALL_DIR/bin/llama-server"
fi

# Verify installed binary and every staged/replaced bundle entry before committing.
if [ -L "$INSTALL_DIR/selfware" ] || [ ! -f "$INSTALL_DIR/selfware" ] || [ ! -s "$INSTALL_DIR/selfware" ] || [ ! -x "$INSTALL_DIR/selfware" ]; then
  err "Post-install verification failed: '${INSTALL_DIR}/selfware' is missing, empty, or not an executable regular file."
  exit 1
fi
if [ "$HAS_STAGED_BIN" -eq 1 ] || [ "$MOVED_BIN" -eq 1 ]; then
  if [ ! -d "$INSTALL_DIR/bin" ] || [ -z "$(ls -A "$INSTALL_DIR/bin" 2>/dev/null)" ]; then
    err "Post-install verification failed: '${INSTALL_DIR}/bin' is missing or empty."
    exit 1
  fi
  if [ -f "$STAGE_DIR/bin/llama-server" ]; then
    if [ -L "$INSTALL_DIR/bin/llama-server" ] || [ ! -f "$INSTALL_DIR/bin/llama-server" ] || [ ! -s "$INSTALL_DIR/bin/llama-server" ] || [ ! -x "$INSTALL_DIR/bin/llama-server" ]; then
      err "Post-install verification failed: '${INSTALL_DIR}/bin/llama-server' is missing, empty, or not executable."
      exit 1
    fi
  fi
fi
if [ "$HAS_STAGED_MODELS" -eq 1 ] || [ "$MOVED_MODELS" -eq 1 ]; then
  if [ ! -d "$INSTALL_DIR/models" ] || [ -z "$(ls -A "$INSTALL_DIR/models" 2>/dev/null)" ]; then
    err "Post-install verification failed: '${INSTALL_DIR}/models' is missing or empty."
    exit 1
  fi
fi
while IFS= read -r backed_entry || [ -n "$backed_entry" ]; do
  [ -n "$backed_entry" ] || continue
  if [ ! -e "${INSTALL_DIR}/${backed_entry}" ] && [ ! -L "${INSTALL_DIR}/${backed_entry}" ]; then
    err "Post-install verification failed: replaced entry '${INSTALL_DIR}/${backed_entry}' is missing."
    exit 1
  fi
  if [ -f "${STAGE_DIR}/${backed_entry}" ] && [ -s "${STAGE_DIR}/${backed_entry}" ] && [ ! -s "${INSTALL_DIR}/${backed_entry}" ]; then
    err "Post-install verification failed: replaced file '${INSTALL_DIR}/${backed_entry}' is empty."
    exit 1
  fi
done < "$BACKUP_MANIFEST"

ABS_INSTALL_DIR="$(cd "$INSTALL_DIR" && pwd -P)"
mkdir -p "$BIN_DIR"
ABS_BIN_DIR="$(cd "$BIN_DIR" && pwd -P)"

if [ "$ABS_BIN_DIR" != "$ABS_INSTALL_DIR" ]; then
  QUOTED_TARGET="$(sh_single_quote "${ABS_INSTALL_DIR}/selfware")"
  WRAPPER_PATH="${ABS_BIN_DIR}/selfware"
  WRAPPER_TMP="${TMP_DIR}/selfware.wrapper"
  cat > "$WRAPPER_TMP" <<EOF
#!/bin/sh
exec ${QUOTED_TARGET} "\$@"
EOF
  chmod 0755 "$WRAPPER_TMP"
  if [ -e "$WRAPPER_PATH" ] || [ -L "$WRAPPER_PATH" ]; then
    WRAPPER_BACKUP="${TMP_DIR}/selfware.wrapper.bak"
    mv "$WRAPPER_PATH" "$WRAPPER_BACKUP"
    WRAPPER_HAD_EXISTING=1
  fi
  WRAPPER_TOUCHED=1
  cp "$WRAPPER_TMP" "$WRAPPER_PATH"
  chmod 0755 "$WRAPPER_PATH"
fi

INSTALL_OK=1
chmod_nosymlink_tree "$BACKUP_DIR"
rm -rf "$BACKUP_DIR"
BACKUP_DIR=""

if [ "$INSTALL_OK" -eq 1 ]; then
  printf '\nInstalled Selfware bundle to: %s\n' "$ABS_INSTALL_DIR"
  if [ "$ABS_BIN_DIR" != "$ABS_INSTALL_DIR" ]; then
    printf 'Created exec wrapper at:     %s/selfware\n' "$ABS_BIN_DIR"
  fi
fi

case ":${PATH:-}:" in
  *":${ABS_BIN_DIR}:"*)
    ;;
  *)
    printf '\nNote: %s is not in your PATH.\n' "$ABS_BIN_DIR"
    printf 'Add it to your shell profile (~/.zshrc or ~/.bashrc):\n'
    # shellcheck disable=SC2016
    printf '  export PATH="%s:$%s"\n' "$ABS_BIN_DIR" "PATH"
    ;;
esac

printf '\nNext steps:\n'
printf '  selfware --version\n'
printf '  selfware boot --auto --guide\n'
printf '  selfware guide --models\n'
printf '  selfware doctor\n'
