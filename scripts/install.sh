#!/usr/bin/env bash
set -euo pipefail

# Day-0 cross-OS binary installer for Selfware (Linux & macOS).
# Compatible with macOS default /bin/bash 3.2.57+ and POSIX userlands.

DEFAULT_REPO="architehc/selfware"
DEFAULT_API_URL="https://api.github.com"
DEFAULT_COSIGN_OIDC_ISSUER="https://token.actions.githubusercontent.com"

INSTALLER_SCRIPT_PATH="${0:-}"
REPO="${SELFWARE_GITHUB_REPO:-${SELFWARE_REPO:-$DEFAULT_REPO}}"
VERSION="${SELFWARE_VERSION:-latest}"
VERSION_EXPLICIT=0
if [ -n "${SELFWARE_VERSION:-}" ]; then
  VERSION_EXPLICIT=1
fi
INSTALL_DIR="${SELFWARE_INSTALL_DIR:-$HOME/.local/share/selfware}"
INSTALL_DIR_EXPLICIT=0
if [ -n "${SELFWARE_INSTALL_DIR:-}" ]; then
  INSTALL_DIR_EXPLICIT=1
fi
BIN_DIR="${SELFWARE_BIN_DIR:-$HOME/.local/bin}"
BIN_DIR_EXPLICIT=0
if [ -n "${SELFWARE_BIN_DIR:-}" ]; then
  BIN_DIR_EXPLICIT=1
fi
CHECKSUMS_URL="${SELFWARE_CHECKSUMS_URL:-}"
EXPECTED_SHA256="${SELFWARE_SHA256:-}"
CALLER_PINNED_SHA256=0
if [ -n "$EXPECTED_SHA256" ]; then
  CALLER_PINNED_SHA256=1
fi
FROM_ARCHIVE="${SELFWARE_FROM_ARCHIVE:-}"
BASE_URL="${SELFWARE_BASE_URL:-}"
API_URL="${SELFWARE_API_URL:-$DEFAULT_API_URL}"
API_URL_EXPLICIT=0
if [ -n "${SELFWARE_API_URL:-}" ]; then
  API_URL_EXPLICIT=1
fi
COSIGN_BIN="${SELFWARE_COSIGN_BIN:-cosign}"
COSIGN_OIDC_ISSUER="${SELFWARE_COSIGN_OIDC_ISSUER:-$DEFAULT_COSIGN_OIDC_ISSUER}"
COSIGN_IDENTITY_REGEXP_OVERRIDE="${SELFWARE_COSIGN_IDENTITY_REGEXP:-}"
DRY_RUN=0
NO_MODIFY_PATH=0
ALLOW_UNVERIFIED=0
if [ "${SELFWARE_ALLOW_UNVERIFIED:-0}" = "1" ]; then
  ALLOW_UNVERIFIED=1
fi
ALLOW_UNVERIFIED_COSIGN=0
if [ "${SELFWARE_ALLOW_UNVERIFIED_COSIGN:-0}" = "1" ]; then
  ALLOW_UNVERIFIED_COSIGN=1
fi

usage() {
  cat <<'EOF'
Usage: install.sh [OPTIONS]

Day-0 binary installer for Selfware (Linux & macOS).
Verifies archive SHA-256 before extraction and preserves the bundled
bin/llama-server runtime and models/ weights beside the selfware binary.

Options:
  --version <TAG|latest>     Release tag (e.g. v0.9.19) or 'latest'
                             (env: SELFWARE_VERSION, default: latest)
  --install-dir <DIR>        Bundle installation directory
                             (env: SELFWARE_INSTALL_DIR, default: ~/.local/share/selfware)
  --bin-dir <DIR>            Directory for 'selfware' exec wrapper
                             (env: SELFWARE_BIN_DIR, default: ~/.local/bin)
  --sha256 <HEX>             Expected 64-char hex SHA-256 digest (highest precedence)
                             (env: SELFWARE_SHA256)
  --from-archive <FILE>      Install offline from a pre-staged local release archive
                             (requires --sha256, --checksums-url, verified cosign
                             .sig+.pem, or --allow-unverified; env: SELFWARE_FROM_ARCHIVE)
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
  --allow-unverified         Allow install ONLY when no trusted checksum/signature
                             source exists (env: SELFWARE_ALLOW_UNVERIFIED=1; a
                             mismatched checksum ALWAYS fails closed)
  --allow-unverified-cosign  Skip cosign signature check ONLY when paired with an
                             explicit caller-pinned --sha256 <64-hex>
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
  if command -v tr >/dev/null 2>&1; then
    printf '%s' "$1" | tr '[:upper:]' '[:lower:]'
  elif [ -x /usr/bin/tr ]; then
    printf '%s' "$1" | /usr/bin/tr '[:upper:]' '[:lower:]'
  else
    printf '%s' "$1"
  fi
}

strip_trailing_slash() {
  local val="$1"
  while [ "${val%/}" != "$val" ]; do
    val="${val%/}"
  done
  printf '%s' "$val"
}

is_valid_sha256() {
  local val="$1"
  if [ "${#val}" -ne 64 ]; then
    return 1
  fi
  case "$val" in
    *[!0-9a-fA-F]*) return 1 ;;
  esac
  return 0
}

is_valid_repo_slug() {
  local slug="$1"
  local owner="${slug%%/*}"
  local rest="${slug#*/}"
  if [ "$owner" = "$slug" ] || [ -z "$owner" ] || [ -z "$rest" ]; then
    return 1
  fi
  case "$rest" in
    */*) return 1 ;;
  esac
  case "${owner}${rest}" in
    *[!A-Za-z0-9_.-]*) return 1 ;;
  esac
  return 0
}

escape_dots_for_regex() {
  local rest="$1"
  local out=""
  local chunk=""
  while :; do
    case "$rest" in
      *.*)
        chunk="${rest%%.*}"
        rest="${rest#*.}"
        out="${out}${chunk}\\."
        ;;
      *)
        out="${out}${rest}"
        break
        ;;
    esac
  done
  printf '%s' "$out"
}

parent_dir_of() {
  local p="$1"
  while [ "$p" != "/" ] && [ "${p%/}" != "$p" ]; do
    p="${p%/}"
  done
  case "$p" in
    /)
      printf '/'
      ;;
    */*)
      local par="${p%/*}"
      if [ -z "$par" ]; then
        printf '/'
      else
        printf '%s' "$par"
      fi
      ;;
    *)
      printf '.'
      ;;
  esac
}

basename_of() {
  local p="$1"
  while [ "$p" != "/" ] && [ "${p%/}" != "$p" ]; do
    p="${p%/}"
  done
  printf '%s' "${p##*/}"
}

run_uname() {
  if command -v uname >/dev/null 2>&1; then
    uname "$1"
  elif [ -x /usr/bin/uname ]; then
    /usr/bin/uname "$1"
  elif [ -x /bin/uname ]; then
    /bin/uname "$1"
  else
    err "Cannot detect OS/architecture: 'uname' not found in PATH, /usr/bin/uname, or /bin/uname."
    exit 1
  fi
}

is_root_user() {
  if [ "${EUID:-}" = "0" ]; then
    return 0
  fi
  if command -v id >/dev/null 2>&1 && [ "$(id -u 2>/dev/null || printf '1')" = "0" ]; then
    return 0
  fi
  if [ -x /usr/bin/id ] && [ "$(/usr/bin/id -u 2>/dev/null || printf '1')" = "0" ]; then
    return 0
  fi
  return 1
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
  elif command -v openssl >/dev/null 2>&1; then
    openssl dgst -sha256 "$file" | awk '{print $NF}' | tr '[:upper:]' '[:lower:]'
  else
    err "No SHA-256 tool is available (expected 'sha256sum', 'shasum', or 'openssl')."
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
    if printf '%s\n' "$line" | grep -E '^[0-9A-Fa-f]{64}[[:space:]]+' >/dev/null 2>&1; then
      hash="$(printf '%s' "$line" | awk '{print $1}')"
      fname="$(printf '%s' "$line" | sed -E 's/^[0-9A-Fa-f]{64}[[:space:]]+\*?//')"
      base_fname="${fname##*/}"
      if [ "$fname" = "$asset_name" ] || [ "$base_fname" = "$asset_name" ]; then
        to_lower "$hash"
        return 0
      fi
    elif printf '%s\n' "$line" | grep -E '^[[:space:]]*[0-9A-Fa-f]{64}[[:space:]]*$' >/dev/null 2>&1; then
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
  local rest="$1"
  local out="'"
  local prefix=""
  while :; do
    case "$rest" in
      *"'"*)
        prefix="${rest%%\'*}"
        rest="${rest#*\'}"
        out="${out}${prefix}'\\''"
        ;;
      *)
        out="${out}${rest}'"
        break
        ;;
    esac
  done
  printf '%s' "$out"
}

sh_quote_arg() {
  local val="$1"
  if [ -z "$val" ]; then
    printf "''"
    return 0
  fi
  case "$val" in
    *[!A-Za-z0-9_./:@=-]*)
      sh_single_quote "$val"
      ;;
    *)
      printf '%s' "$val"
      ;;
  esac
}

detect_package_manager() {
  local candidate=""
  if [ "${TARGET_OS:-}" = "macos" ]; then
    for candidate in brew pkg apt-get dnf yum pacman apk zypper; do
      if command -v "$candidate" >/dev/null 2>&1; then
        printf '%s' "$candidate"
        return 0
      fi
    done
    printf 'brew'
    return 0
  fi

  for candidate in apt-get dnf yum pacman apk zypper pkg brew; do
    if command -v "$candidate" >/dev/null 2>&1; then
      printf '%s' "$candidate"
      return 0
    fi
  done

  if [ -r /etc/os-release ]; then
    local os_line="" os_id="" os_like="" k="" v=""
    while IFS= read -r os_line || [ -n "$os_line" ]; do
      case "$os_line" in
        ID=*|ID_LIKE=*)
          k="${os_line%%=*}"
          v="${os_line#*=}"
          v="${v#\"}"
          v="${v%\"}"
          v="${v#\'}"
          v="${v%\'}"
          if [ "$k" = "ID" ]; then
            os_id="$v"
          else
            os_like="$v"
          fi
          ;;
      esac
    done < /etc/os-release
    case " ${os_id} ${os_like} " in
      *debian*|*ubuntu*)
        printf 'apt-get'
        return 0
        ;;
      *fedora*|*rhel*|*centos*|*rocky*|*almalinux*|*amzn*)
        if [ -x /usr/bin/dnf ]; then
          printf 'dnf'
        elif [ -x /usr/bin/yum ]; then
          printf 'yum'
        else
          printf 'dnf'
        fi
        return 0
        ;;
      *arch*|*manjaro*)
        printf 'pacman'
        return 0
        ;;
      *alpine*)
        printf 'apk'
        return 0
        ;;
      *suse*|*sles*)
        printf 'zypper'
        return 0
        ;;
      *freebsd*)
        printf 'pkg'
        return 0
        ;;
    esac
  fi

  if [ -x /usr/bin/apt-get ]; then
    printf 'apt-get'
  elif [ -x /usr/bin/dnf ]; then
    printf 'dnf'
  elif [ -x /usr/bin/yum ]; then
    printf 'yum'
  elif [ -x /usr/bin/pacman ]; then
    printf 'pacman'
  elif [ -x /sbin/apk ] || [ -x /usr/bin/apk ]; then
    printf 'apk'
  elif [ -x /usr/bin/zypper ]; then
    printf 'zypper'
  elif [ -x /usr/sbin/pkg ] || [ -x /usr/bin/pkg ]; then
    printf 'pkg'
  else
    printf ''
  fi
}

is_dir_target_writable() {
  local raw_dir="$1"
  local norm="$raw_dir"
  local ancestor=""
  local parent=""
  if [ -z "$norm" ]; then
    return 1
  fi
  while [ "$norm" != "/" ] && [ "${norm%/}" != "$norm" ]; do
    norm="${norm%/}"
  done
  if [ -L "$norm" ]; then
    return 1
  fi
  if [ -e "$norm" ] && [ ! -d "$norm" ]; then
    return 1
  fi
  ancestor="$norm"
  while [ ! -e "$ancestor" ] && [ ! -L "$ancestor" ]; do
    parent="$(parent_dir_of "$ancestor")"
    if [ "$parent" = "$ancestor" ]; then
      break
    fi
    ancestor="$parent"
  done
  if [ -L "$ancestor" ] && [ ! -e "$ancestor" ]; then
    return 1
  fi
  [ -d "$ancestor" ] && [ -w "$ancestor" ] && [ -x "$ancestor" ]
}

build_rerun_command() {
  local mode="${1:-full}"
  local cmd=""
  local remote_installer_url=""
  if [ -n "$INSTALLER_SCRIPT_PATH" ] && [ -f "$INSTALLER_SCRIPT_PATH" ]; then
    cmd="bash $(sh_quote_arg "$INSTALLER_SCRIPT_PATH")"
  else
    if [ -n "${RESOLVED_TAG:-}" ]; then
      remote_installer_url="https://github.com/${REPO}/releases/download/${RESOLVED_TAG}/install.sh"
    elif [ "$VERSION" != "latest" ]; then
      remote_installer_url="https://github.com/${REPO}/releases/download/${VERSION}/install.sh"
    else
      remote_installer_url="https://github.com/${REPO}/releases/latest/download/install.sh"
    fi
    cmd="curl -fsSL $(sh_quote_arg "$remote_installer_url") | bash -s --"
  fi

  if [ "$VERSION_EXPLICIT" -eq 1 ] || [ "$VERSION" != "latest" ]; then
    cmd="${cmd} --version $(sh_quote_arg "$VERSION")"
  fi
  if [ -n "$FROM_ARCHIVE" ]; then
    cmd="${cmd} --from-archive $(sh_quote_arg "$FROM_ARCHIVE")"
  fi
  if [ -n "$BASE_URL" ]; then
    cmd="${cmd} --base-url $(sh_quote_arg "$BASE_URL")"
  fi
  if [ "$API_URL_EXPLICIT" -eq 1 ]; then
    cmd="${cmd} --api-url $(sh_quote_arg "$API_URL")"
  fi
  if [ -n "$CHECKSUMS_URL" ]; then
    cmd="${cmd} --checksums-url $(sh_quote_arg "$CHECKSUMS_URL")"
  fi
  if [ "$CALLER_PINNED_SHA256" -eq 1 ] && [ "$mode" != "without-sha" ]; then
    cmd="${cmd} --sha256 $(sh_quote_arg "$EXPECTED_SHA256")"
  fi
  if [ "$mode" = "user-local" ]; then
    cmd="${cmd} --install-dir \"\$HOME/.local/bin\""
    if [ "$BIN_DIR_EXPLICIT" -eq 1 ]; then
      if is_dir_target_writable "$BIN_DIR"; then
        cmd="${cmd} --bin-dir $(sh_quote_arg "$BIN_DIR")"
      else
        cmd="${cmd} --bin-dir \"\$HOME/.local/bin\""
      fi
    fi
  else
    if [ "$INSTALL_DIR_EXPLICIT" -eq 1 ]; then
      cmd="${cmd} --install-dir $(sh_quote_arg "$INSTALL_DIR")"
    fi
    if [ "$BIN_DIR_EXPLICIT" -eq 1 ]; then
      cmd="${cmd} --bin-dir $(sh_quote_arg "$BIN_DIR")"
    fi
  fi
  if [ "$NO_MODIFY_PATH" -eq 1 ]; then
    cmd="${cmd} --no-modify-path"
  fi
  if [ "$ALLOW_UNVERIFIED" -eq 1 ]; then
    cmd="${cmd} --allow-unverified"
  fi
  if [ "$ALLOW_UNVERIFIED_COSIGN" -eq 1 ] && [ "$mode" != "without-sha" ]; then
    cmd="${cmd} --allow-unverified-cosign"
  fi
  printf '%s' "$cmd"
}

append_unique_word() {
  local list="$1"
  local word="$2"
  case " ${list} " in
    *" ${word} "*)
      printf '%s' "$list"
      ;;
    *)
      if [ -z "$list" ]; then
        printf '%s' "$word"
      else
        printf '%s %s' "$list" "$word"
      fi
      ;;
  esac
}

check_required_cli_tools() {
  local need_curl=0 need_tar=0 need_gzip=0 need_unzip=0 need_sha256=0
  local missing_tools=""

  if [ -z "$FROM_ARCHIVE" ] || [ -n "$CHECKSUMS_URL" ]; then
    if ! command -v curl >/dev/null 2>&1; then
      need_curl=1
      missing_tools="$(append_unique_word "$missing_tools" "curl")"
    fi
  fi

  if [ "$ARCHIVE_EXT" = "tar.gz" ]; then
    if ! command -v tar >/dev/null 2>&1; then
      need_tar=1
      missing_tools="$(append_unique_word "$missing_tools" "tar")"
    fi
    if ! command -v gzip >/dev/null 2>&1; then
      need_gzip=1
      missing_tools="$(append_unique_word "$missing_tools" "gzip")"
    fi
  else
    if ! command -v unzip >/dev/null 2>&1; then
      need_unzip=1
      missing_tools="$(append_unique_word "$missing_tools" "unzip")"
    fi
  fi

  if ! command -v sha256sum >/dev/null 2>&1 && ! command -v shasum >/dev/null 2>&1 && ! command -v openssl >/dev/null 2>&1; then
    need_sha256=1
    if [ -z "$missing_tools" ]; then
      missing_tools="sha256sum (or shasum/openssl)"
    else
      missing_tools="${missing_tools}, sha256sum (or shasum/openssl)"
    fi
  fi

  if [ "$need_curl" -eq 0 ] && [ "$need_tar" -eq 0 ] && [ "$need_gzip" -eq 0 ] && [ "$need_unzip" -eq 0 ] && [ "$need_sha256" -eq 0 ]; then
    return 0
  fi

  local pm="" sudo_prefix="" pkgs="" rerun_cmd=""
  pm="$(detect_package_manager)"
  if ! is_root_user; then
    sudo_prefix="sudo "
  fi

  if [ "$need_curl" -eq 1 ]; then
    pkgs="$(append_unique_word "$pkgs" "curl")"
  fi
  if [ "$need_tar" -eq 1 ]; then
    case "$pm" in
      brew) pkgs="$(append_unique_word "$pkgs" "gnu-tar")" ;;
      pkg) pkgs="$(append_unique_word "$pkgs" "gtar")" ;;
      *) pkgs="$(append_unique_word "$pkgs" "tar")" ;;
    esac
  fi
  if [ "$need_gzip" -eq 1 ]; then
    pkgs="$(append_unique_word "$pkgs" "gzip")"
  fi
  if [ "$need_unzip" -eq 1 ]; then
    pkgs="$(append_unique_word "$pkgs" "unzip")"
  fi
  if [ "$need_sha256" -eq 1 ]; then
    pkgs="$(append_unique_word "$pkgs" "coreutils")"
  fi

  rerun_cmd="$(build_rerun_command "full")"

  err "Missing required installer prerequisite tool(s): ${missing_tools}."
  printf 'No files were downloaded and no system changes were made.\n\n' >&2
  printf 'Install the missing prerequisite(s) and re-run:\n' >&2
  case "$pm" in
    brew)
      printf '  brew install %s\n' "$pkgs" >&2
      ;;
    apt-get)
      printf '  %sapt-get update && %sapt-get install -y %s\n' "$sudo_prefix" "$sudo_prefix" "$pkgs" >&2
      ;;
    dnf)
      printf '  %sdnf install -y %s\n' "$sudo_prefix" "$pkgs" >&2
      ;;
    yum)
      printf '  %syum install -y %s\n' "$sudo_prefix" "$pkgs" >&2
      ;;
    pacman)
      printf '  %spacman -Sy --needed %s\n' "$sudo_prefix" "$pkgs" >&2
      ;;
    apk)
      printf '  %sapk add --no-cache %s\n' "$sudo_prefix" "$pkgs" >&2
      ;;
    zypper)
      printf '  %szypper install -y %s\n' "$sudo_prefix" "$pkgs" >&2
      ;;
    pkg)
      printf '  %spkg install -y %s\n' "$sudo_prefix" "$pkgs" >&2
      ;;
    *)
      printf '  # Debian / Ubuntu:\n' >&2
      printf '  %sapt-get update && %sapt-get install -y %s\n' "$sudo_prefix" "$sudo_prefix" "$pkgs" >&2
      printf '  # Fedora / RHEL:\n' >&2
      printf '  %sdnf install -y %s\n' "$sudo_prefix" "$pkgs" >&2
      printf '  # Alpine:\n' >&2
      printf '  %sapk add --no-cache %s\n' "$sudo_prefix" "$pkgs" >&2
      ;;
  esac
  printf '  %s\n' "$rerun_cmd" >&2
  exit 1
}

check_install_dir_writable() {
  local target="$INSTALL_DIR"
  local ancestor=""
  local parent=""
  local reason=""
  local user_local_cmd=""
  local full_cmd=""

  if [ -z "$target" ]; then
    err "--install-dir must not be empty."
    exit 1
  fi
  while [ "$target" != "/" ] && [ "${target%/}" != "$target" ]; do
    target="${target%/}"
  done

  if [ -L "$target" ]; then
    err "Refusing to install into symbolic link destination: $INSTALL_DIR"
    exit 1
  fi

  if [ -e "$target" ] && [ ! -d "$target" ]; then
    reason="'${target}' exists and is not a directory"
    ancestor="$target"
  else
    ancestor="$target"
    while [ ! -e "$ancestor" ] && [ ! -L "$ancestor" ]; do
      parent="$(parent_dir_of "$ancestor")"
      if [ "$parent" = "$ancestor" ]; then
        break
      fi
      ancestor="$parent"
    done

    if [ -L "$ancestor" ] && [ ! -e "$ancestor" ]; then
      reason="ancestor '${ancestor}' is a broken symbolic link"
    elif [ ! -d "$ancestor" ]; then
      reason="ancestor '${ancestor}' exists and is not a directory"
    elif [ ! -w "$ancestor" ] || [ ! -x "$ancestor" ]; then
      reason="current user does not have write permission on '${ancestor}'"
    fi
  fi

  if [ -z "$reason" ]; then
    return 0
  fi

  user_local_cmd="$(build_rerun_command "user-local")"
  full_cmd="$(build_rerun_command "full")"

  err "Install directory '${INSTALL_DIR}' is not writable (${reason})."
  printf 'No files were downloaded and no system changes were made.\n\n' >&2
  printf 'Choose one of these copyable recovery options:\n\n' >&2
  printf '  1. User-local install (Recommended — no sudo required):\n' >&2
  printf '     %s\n' "$user_local_cmd" >&2
  printf '     export PATH="%s/.local/bin:%s"\n\n' "\$HOME" "\$PATH" >&2
  printf '  2. System-wide install with elevated privileges:\n' >&2
  printf '     sudo %s\n' "$full_cmd" >&2
  exit 1
}

print_missing_cosign_recovery() {
  local pm="" sudo_prefix="" cosign_arch="amd64" full_cmd="" pinned_base_cmd="" release_page=""
  pm="$(detect_package_manager)"
  if ! is_root_user; then
    sudo_prefix="sudo "
  fi
  if [ "$TARGET_ARCH" = "aarch64" ]; then
    cosign_arch="arm64"
  fi
  full_cmd="$(build_rerun_command "full")"
  pinned_base_cmd="$(build_rerun_command "without-sha")"
  if [ -n "${RESOLVED_TAG:-}" ]; then
    release_page="https://github.com/${REPO}/releases/tag/${RESOLVED_TAG}"
  elif [ "$VERSION" = "latest" ]; then
    release_page="https://github.com/${REPO}/releases/latest"
  else
    release_page="https://github.com/${REPO}/releases/tag/${VERSION}"
  fi

  err "Cannot cryptographically verify remote release archive '${ASSET}': '${COSIGN_BIN}' is not installed and no explicit --sha256 <64-hex> pin was supplied."
  printf 'Stopped before downloading %s (0 archive bytes transferred).\n\n' "$ASSET" >&2
  printf 'Choose one of these copyable recovery options:\n\n' >&2
  printf '  1. Install Sigstore cosign (Recommended) and re-run:\n' >&2
  if [ "$TARGET_OS" = "macos" ]; then
    printf '     brew install cosign\n' >&2
  else
    case "$pm" in
      pacman)
        printf '     %spacman -Sy --needed cosign\n' "$sudo_prefix" >&2
        ;;
      apk)
        printf '     %sapk add --no-cache cosign\n' "$sudo_prefix" >&2
        ;;
      zypper)
        printf '     %szypper install -y cosign\n' "$sudo_prefix" >&2
        ;;
      brew)
        printf '     brew install cosign\n' >&2
        ;;
      *)
        if command -v go >/dev/null 2>&1; then
          printf '     go install github.com/sigstore/cosign/v2/cmd/cosign@latest\n' >&2
        else
          printf '     curl -fsSLO "https://github.com/sigstore/cosign/releases/latest/download/cosign-linux-%s" && chmod +x "cosign-linux-%s" && %smv "cosign-linux-%s" /usr/local/bin/cosign\n' "$cosign_arch" "$cosign_arch" "$sudo_prefix" "$cosign_arch" >&2
        fi
        ;;
    esac
  fi
  printf '     %s\n\n' "$full_cmd" >&2
  printf '  2. Or verify the SHA-256 checksum out-of-band (%s) and pin it explicitly:\n' "$release_page" >&2
  if [ -n "$EXPECTED_SHA256" ]; then
    printf '     Observed digest from %s:\n' "${CHECKSUM_SOURCE:-remote manifest}" >&2
    printf '       %s (unauthenticated remote digest — verify out-of-band before pinning)\n' "$EXPECTED_SHA256" >&2
  fi
  printf '     %s --sha256 <64-hex> --allow-unverified-cosign\n' "$pinned_base_cmd" >&2
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --version)
      [ "$#" -ge 2 ] || { err "--version requires a value"; exit 1; }
      VERSION="$2"
      VERSION_EXPLICIT=1
      shift 2
      ;;
    --version=*)
      VERSION="${1#*=}"
      VERSION_EXPLICIT=1
      shift
      ;;
    --install-dir)
      [ "$#" -ge 2 ] || { err "--install-dir requires a value"; exit 1; }
      INSTALL_DIR="$2"
      INSTALL_DIR_EXPLICIT=1
      shift 2
      ;;
    --install-dir=*)
      INSTALL_DIR="${1#*=}"
      INSTALL_DIR_EXPLICIT=1
      shift
      ;;
    --bin-dir)
      [ "$#" -ge 2 ] || { err "--bin-dir requires a value"; exit 1; }
      BIN_DIR="$2"
      BIN_DIR_EXPLICIT=1
      shift 2
      ;;
    --bin-dir=*)
      BIN_DIR="${1#*=}"
      BIN_DIR_EXPLICIT=1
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
      CALLER_PINNED_SHA256=1
      shift 2
      ;;
    --sha256=*)
      EXPECTED_SHA256="${1#*=}"
      CALLER_PINNED_SHA256=1
      shift
      ;;
    --from-archive|--offline-archive)
      [ "$#" -ge 2 ] || { err "$1 requires a value"; exit 1; }
      FROM_ARCHIVE="$2"
      shift 2
      ;;
    --from-archive=*|--offline-archive=*)
      FROM_ARCHIVE="${1#*=}"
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
    --allow-unverified-cosign)
      ALLOW_UNVERIFIED_COSIGN=1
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

if ! is_valid_repo_slug "$REPO"; then
  err "Invalid GitHub repository slug '${REPO}' (expected <owner>/<repo>)."
  exit 1
fi
ESCAPED_REPO="$(escape_dots_for_regex "$REPO")"
if [ -n "$COSIGN_IDENTITY_REGEXP_OVERRIDE" ]; then
  COSIGN_IDENTITY_REGEXP="$COSIGN_IDENTITY_REGEXP_OVERRIDE"
else
  COSIGN_IDENTITY_REGEXP="^https://github\\.com/${ESCAPED_REPO}/\\.github/workflows/release\\.yml@refs/(tags/v.+|heads/main)$"
fi

if [ -n "$EXPECTED_SHA256" ]; then
  EXPECTED_SHA256="$(to_lower "$EXPECTED_SHA256")"
  if ! is_valid_sha256 "$EXPECTED_SHA256"; then
    err "Invalid --sha256 value (expected 64 hex characters): $EXPECTED_SHA256"
    exit 1
  fi
else
  CALLER_PINNED_SHA256=0
fi

if [ "$ALLOW_UNVERIFIED_COSIGN" -eq 1 ] && [ "$CALLER_PINNED_SHA256" -ne 1 ]; then
  err "--allow-unverified-cosign requires an explicit caller-pinned --sha256 <64-hex> digest."
  exit 1
fi

RAW_OS="$(run_uname -s)"
RAW_ARCH="$(run_uname -m)"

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

if [ -n "$FROM_ARCHIVE" ]; then
  ASSET="$(basename_of "$FROM_ARCHIVE")"
  case "$ASSET" in
    *.tar.gz|*.tgz) ARCHIVE_EXT="tar.gz" ;;
    *.zip) ARCHIVE_EXT="zip" ;;
  esac
  RELEASE_BASE="local"
  ASSET_URL="file://${FROM_ARCHIVE}"
elif [ -n "$BASE_URL" ]; then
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
  elif [ -n "$FROM_ARCHIVE" ]; then
    CHECKSUM_SOURCE="local --from-archive (${FROM_ARCHIVE}; requires cosign .sig+.pem or --allow-unverified)"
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
  printf '  Cosign identity: %s\n' "$COSIGN_IDENTITY_REGEXP"
  printf '  Install dir:     %s\n' "$INSTALL_DIR"
  printf '  Bin dir:         %s\n' "$BIN_DIR"
  printf '  No modify PATH:  %s\n' "$NO_MODIFY_PATH"
  exit 0
fi

check_required_cli_tools
check_install_dir_writable

TMP_DIR="$(mktemp -d)"
BACKUP_DIR=""
DEST_STAGE_DIR=""
BACKUP_MANIFEST=""
CREATED_MANIFEST=""
WRAPPER_PATH=""
WRAPPER_STAGE=""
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

fsync_tree() {
  local root="$1"
  local anchor_dir="${2:-${INSTALL_DIR:-}}"
  if [ -L "$root" ] || [ ! -e "$root" ]; then
    return 0
  fi
  if command -v python3 >/dev/null 2>&1; then
    python3 - "$root" "$anchor_dir" <<'PY' 2>/dev/null || sync
import errno, fcntl, os, stat, sys

F_FULLFSYNC = getattr(fcntl, "F_FULLFSYNC", 51)
NOFOLLOW = getattr(os, "O_NOFOLLOW", 0)
ODIR = getattr(os, "O_DIRECTORY", 0)

def flush_fd(fd, is_dir=False):
    if sys.platform == "darwin":
        try:
            fcntl.fcntl(fd, F_FULLFSYNC)
        except OSError as exc:
            if not (
                is_dir
                and exc.errno in (
                    errno.ENOTSUP,
                    getattr(errno, "EOPNOTSUPP", errno.ENOTSUP),
                    errno.EINVAL,
                )
            ):
                raise
    try:
        os.fsync(fd)
    except OSError as exc:
        if not (
            is_dir
            and exc.errno in (
                errno.EINVAL,
                errno.EBADF,
                errno.ENOTSUP,
                getattr(errno, "EOPNOTSUPP", errno.ENOTSUP),
            )
        ):
            raise

def sync_file(p):
    try:
        st = os.lstat(p)
    except FileNotFoundError:
        return
    if stat.S_ISLNK(st.st_mode) or not stat.S_ISREG(st.st_mode):
        return
    orig_mode = stat.S_IMODE(st.st_mode)
    mode_changed = False
    fd = -1
    try:
        fd = os.open(p, os.O_RDWR | NOFOLLOW)
    except PermissionError:
        if (orig_mode & stat.S_IWUSR) == 0:
            try:
                os.chmod(p, orig_mode | stat.S_IWUSR)
                mode_changed = True
                fd = os.open(p, os.O_RDWR | NOFOLLOW)
            except OSError:
                fd = os.open(p, os.O_RDONLY | NOFOLLOW)
        else:
            fd = os.open(p, os.O_RDONLY | NOFOLLOW)
    try:
        fst = os.fstat(fd)
        if stat.S_ISREG(fst.st_mode):
            flush_fd(fd, is_dir=False)
    finally:
        if fd >= 0:
            os.close(fd)
        if mode_changed:
            try:
                os.chmod(p, orig_mode)
            except OSError:
                pass

def sync_dir(p, allow_perm_skip=False):
    try:
        st = os.lstat(p)
    except FileNotFoundError:
        return
    except PermissionError:
        if allow_perm_skip:
            return
        raise
    if stat.S_ISLNK(st.st_mode) or not stat.S_ISDIR(st.st_mode):
        return
    try:
        fd = os.open(p, os.O_RDONLY | ODIR | NOFOLLOW)
    except PermissionError:
        if allow_perm_skip:
            return
        raise
    try:
        flush_fd(fd, is_dir=True)
    finally:
        os.close(fd)

top = sys.argv[1]
anchor = sys.argv[2] if len(sys.argv) > 2 else ""
synced_dirs = set()

def record_sync_dir(d, allow_perm_skip=False):
    ad = os.path.abspath(d)
    if ad in synced_dirs:
        return
    synced_dirs.add(ad)
    sync_dir(ad, allow_perm_skip=allow_perm_skip)

if os.path.isdir(top) and not os.path.islink(top):
    for dirpath, _dirnames, filenames in os.walk(top, topdown=False, followlinks=False):
        for fn in filenames:
            sync_file(os.path.join(dirpath, fn))
        record_sync_dir(dirpath)
    record_sync_dir(top)
else:
    sync_file(top)

abs_top = os.path.abspath(top)
parent_dir = os.path.dirname(abs_top)
if parent_dir:
    record_sync_dir(parent_dir, allow_perm_skip=True)

if anchor:
    abs_anchor = os.path.abspath(anchor)
    install_parent = os.path.dirname(abs_anchor)
    cur = parent_dir
    while cur:
        above_anchor = (cur != abs_anchor and not cur.startswith(abs_anchor + os.sep))
        record_sync_dir(cur, allow_perm_skip=above_anchor)
        if cur == install_parent:
            break
        nxt = os.path.dirname(cur)
        if nxt == cur:
            break
        cur = nxt
PY
  else
    sync
  fi
}

fsync_path() {
  fsync_tree "$1" "${2:-${INSTALL_DIR:-}}"
}

try_atomic_exchange() {
  local src_path="$1"
  local dst_path="$2"
  if ! command -v python3 >/dev/null 2>&1; then
    return 1
  fi
  python3 - "$src_path" "$dst_path" <<'PY' 2>/dev/null
import ctypes, ctypes.util, os, sys

src = os.fsencode(sys.argv[1])
dst = os.fsencode(sys.argv[2])

def load_libc():
    try:
        return ctypes.CDLL(None, use_errno=True)
    except OSError:
        lib_name = ctypes.util.find_library("c") or "libc.so.6"
        return ctypes.CDLL(lib_name, use_errno=True)

libc = load_libc()
if sys.platform == "darwin" and hasattr(libc, "renamex_np"):
    fn = libc.renamex_np
    fn.argtypes = [ctypes.c_char_p, ctypes.c_char_p, ctypes.c_uint]
    fn.restype = ctypes.c_int
    if fn(src, dst, 0x00000002) == 0:
        sys.exit(0)
    sys.exit(1)

if sys.platform.startswith("linux") and hasattr(libc, "renameat2"):
    fn = libc.renameat2
    fn.argtypes = [ctypes.c_int, ctypes.c_char_p, ctypes.c_int, ctypes.c_char_p, ctypes.c_uint]
    fn.restype = ctypes.c_int
    if fn(-100, src, -100, dst, 2) == 0:
        sys.exit(0)
    sys.exit(1)

sys.exit(2)
PY
}

# Snapshot an existing file, symlink, or directory tree into $BACKUP_DIR via hard links
# WITHOUT moving the live entry off its installed path (`AGENTS.md` Rule 3 / Issue 5).
snapshot_backup_entry() {
  local src="$1"
  local dst="$2"
  local dst_parent
  dst_parent="$(dirname "$dst")"
  mkdir -p "$dst_parent"
  if [ -L "$src" ]; then
    local link_target
    link_target="$(readlink "$src")"
    ln -s "$link_target" "$dst"
    return 0
  fi
  if [ -f "$src" ]; then
    if ! ln "$src" "$dst" 2>/dev/null; then
      cp -p "$src" "$dst"
      fsync_path "$dst"
    fi
    return 0
  fi
  if [ -d "$src" ]; then
    mkdir -p "$dst"
    local sub_rel sub_src sub_dst
    while IFS= read -r sub_rel; do
      sub_rel="${sub_rel#./}"
      [ -n "$sub_rel" ] || continue
      sub_src="${src}/${sub_rel}"
      sub_dst="${dst}/${sub_rel}"
      if [ -L "$sub_src" ]; then
        mkdir -p "$(dirname "$sub_dst")"
        ln -s "$(readlink "$sub_src")" "$sub_dst"
      elif [ -d "$sub_src" ]; then
        mkdir -p "$sub_dst"
      elif [ -f "$sub_src" ]; then
        mkdir -p "$(dirname "$sub_dst")"
        if ! ln "$sub_src" "$sub_dst" 2>/dev/null; then
          cp -p "$sub_src" "$sub_dst"
          fsync_path "$sub_dst"
        fi
      fi
    done <<EOF_SNAP
$(cd "$src" && find . -mindepth 1)
EOF_SNAP
    fsync_tree "$dst"
    return 0
  fi
  cp -RPp "$src" "$dst"
  fsync_tree "$dst"
}

RESTORE_DIR_IDX=0
# Restore a backed-up file/symlink over $dst, treating an untouched hard-link pair
# (`$src -ef $dst`, where GNU coreutils `mv`/`cp` exit 1 with "are the same file")
# as already in place while still failing closed on genuine rename/copy errors.
restore_file_or_same_hardlink() {
  local src="$1"
  local dst="$2"
  local mv_err=""
  if [ -f "$dst" ] && [ ! -L "$dst" ]; then
    chmod u+w "$dst" 2>/dev/null || true
  fi
  if mv_err="$(LC_ALL=C mv -f "$src" "$dst" 2>&1)"; then
    return 0
  fi
  case "$mv_err" in
    *"are the same file"*)
      if [ ! -L "$src" ] && [ ! -L "$dst" ] && [ "$src" -ef "$dst" ]; then
        return 0
      fi
      ;;
  esac
  cp -RPp "$src" "$dst" 2>/dev/null
}

restore_backup_dir_in_place() {
  local bdir="$1"
  local rdir="$2"
  local child bsub rsub expected_manifest
  RESTORE_DIR_IDX=$((RESTORE_DIR_IDX + 1))
  expected_manifest="${TMP_DIR}/restore_expected_${RESTORE_DIR_IDX}.lst"
  : > "$expected_manifest"
  mkdir -p "$rdir" 2>/dev/null || return 1
  chmod u+rwx "$rdir" 2>/dev/null || true
  while IFS= read -r child; do
    child="${child#./}"
    [ -n "$child" ] || continue
    printf '%s\n' "$child" >> "$expected_manifest"
    bsub="${bdir}/${child}"
    rsub="${rdir}/${child}"
    if [ -d "$bsub" ] && [ ! -L "$bsub" ]; then
      if [ ! -L "$rsub" ] && [ ! -e "$rsub" ]; then
        if ! mv "$bsub" "$rsub" 2>/dev/null; then
          cp -RPp "$bsub" "$rsub" 2>/dev/null || return 1
        fi
      elif [ -d "$rsub" ] && [ ! -L "$rsub" ]; then
        restore_backup_dir_in_place "$bsub" "$rsub" || return 1
      elif try_atomic_exchange "$bsub" "$rsub"; then
        :
      else
        return 1
      fi
    else
      if [ -d "$rsub" ]; then
        if ! try_atomic_exchange "$bsub" "$rsub"; then
          return 1
        fi
      else
        restore_file_or_same_hardlink "$bsub" "$rsub" || return 1
      fi
    fi
  done <<EOF_RESTORE_DIR
$(cd "$bdir" && find . -mindepth 1 -maxdepth 1)
EOF_RESTORE_DIR

  while IFS= read -r child; do
    child="${child#./}"
    [ -n "$child" ] || continue
    if ! grep -Fxq "$child" "$expected_manifest" 2>/dev/null; then
      rsub="${rdir}/${child}"
      if [ -L "$rsub" ]; then
        rm -f "$rsub" 2>/dev/null || true
      elif [ -e "$rsub" ]; then
        chmod_nosymlink_tree "$rsub"
        rm -rf "$rsub" 2>/dev/null || true
      fi
    fi
  done <<EOF_PRUNE_RESTORE
$(cd "$rdir" && find . -mindepth 1 -maxdepth 1)
EOF_PRUNE_RESTORE
  rm -f "$expected_manifest" 2>/dev/null || true
  return 0
}

INSTALL_OK=0
cleanup() {
  local exit_code=$?
  set +e
  local restore_failed=0
  if [ -n "$WRAPPER_STAGE" ] && [ ! -L "$WRAPPER_STAGE" ] && [ -e "$WRAPPER_STAGE" ]; then
    rm -f "$WRAPPER_STAGE" 2>/dev/null || true
  fi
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
        if { [ ! -d "$backup_item" ] || [ -L "$backup_item" ]; } && [ ! -d "$restore_target" ]; then
          if ! restore_file_or_same_hardlink "$backup_item" "$restore_target"; then
            restore_failed=1
            continue
          fi
        elif [ -d "$backup_item" ] && [ ! -L "$backup_item" ] && [ -d "$restore_target" ] && [ ! -L "$restore_target" ]; then
          chmod_nosymlink_tree "$restore_target"
          if ! restore_backup_dir_in_place "$backup_item" "$restore_target"; then
            restore_failed=1
            continue
          fi
        elif [ ! -L "$restore_target" ] && [ ! -e "$restore_target" ]; then
          if ! mv "$backup_item" "$restore_target" 2>/dev/null; then
            if ! cp -RPp "$backup_item" "$restore_target" 2>/dev/null; then
              restore_failed=1
              continue
            fi
          fi
        else
          if [ ! -L "$restore_target" ] && [ -e "$restore_target" ]; then
            chmod_nosymlink_tree "$restore_target"
          fi
          if ! try_atomic_exchange "$backup_item" "$restore_target"; then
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
      if [ "$WRAPPER_HAD_EXISTING" -eq 1 ] && { [ -e "$WRAPPER_BACKUP" ] || [ -L "$WRAPPER_BACKUP" ]; }; then
        mv -f "$WRAPPER_BACKUP" "$WRAPPER_PATH" 2>/dev/null || cp -RPp "$WRAPPER_BACKUP" "$WRAPPER_PATH" 2>/dev/null || true
      else
        rm -f "$WRAPPER_PATH" 2>/dev/null || true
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
    fsync_path "$INSTALL_DIR"
  fi

  if [ -n "$DEST_STAGE_DIR" ] && [ ! -L "$DEST_STAGE_DIR" ] && [ -d "$DEST_STAGE_DIR" ] && [ "$restore_failed" -eq 0 ]; then
    chmod_nosymlink_tree "$DEST_STAGE_DIR"
    rm -rf "$DEST_STAGE_DIR" 2>/dev/null || true
  fi
  if [ -n "$BACKUP_DIR" ] && [ ! -L "$BACKUP_DIR" ] && [ -d "$BACKUP_DIR" ] && [ "$restore_failed" -eq 0 ]; then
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

HARD_MAX_ARCHIVE_BYTES=536870912
HARD_MAX_UNCOMPRESSED_BYTES=1610612736
HARD_MAX_ARCHIVE_ENTRIES=256

resolve_bounded_limit() {
  local raw="$1"
  local hard_max="$2"
  case "$raw" in
    ''|*[!0-9]*)
      printf '%s\n' "$hard_max"
      return 0
      ;;
  esac
  if [ "$raw" -le 0 ] || [ "$raw" -gt "$hard_max" ]; then
    printf '%s\n' "$hard_max"
  else
    printf '%s\n' "$raw"
  fi
}

MAX_ARCHIVE_BYTES="$(resolve_bounded_limit "${SELFWARE_MAX_ARCHIVE_BYTES:-}" "$HARD_MAX_ARCHIVE_BYTES")"
MAX_UNCOMPRESSED_BYTES="$(resolve_bounded_limit "${SELFWARE_MAX_UNCOMPRESSED_BYTES:-}" "$HARD_MAX_UNCOMPRESSED_BYTES")"
MAX_ARCHIVE_ENTRIES="$(resolve_bounded_limit "${SELFWARE_MAX_ARCHIVE_ENTRIES:-}" "$HARD_MAX_ARCHIVE_ENTRIES")"

assert_compressed_archive_size() {
  local archive_file="$1"
  local label="$2"
  local size_bytes=""
  if [ ! -f "$archive_file" ]; then
    err "Archive file does not exist or is not a regular file: ${label}"
    exit 1
  fi
  size_bytes="$(wc -c < "$archive_file" | tr -d '[:space:]')"
  case "$size_bytes" in
    ''|*[!0-9]*)
      err "Could not measure compressed archive size for '${label}'."
      exit 1
      ;;
  esac
  if [ "$size_bytes" -le 0 ]; then
    err "Refusing empty archive '${label}' (0 bytes)."
    exit 1
  fi
  if [ "$size_bytes" -gt "$MAX_ARCHIVE_BYTES" ]; then
    err "Refusing archive '${label}': compressed archive size (${size_bytes} bytes) exceeds ${MAX_ARCHIVE_BYTES}-byte safety limit."
    exit 1
  fi
}

verify_archive_extraction_bounds() {
  local archive_file="$1"
  local archive_ext="$2"
  local label="$3"

  assert_compressed_archive_size "$archive_file" "$label"

  if command -v python3 >/dev/null 2>&1; then
    if ! python3 - "$archive_file" "$archive_ext" "$label" "$MAX_ARCHIVE_ENTRIES" "$MAX_UNCOMPRESSED_BYTES" <<'PY'
import stat
import sys
import tarfile
import zipfile

archive_file, archive_ext, label = sys.argv[1], sys.argv[2], sys.argv[3]
max_entries = int(sys.argv[4])
max_uncompressed = int(sys.argv[5])

def check_member_path(raw_name: str) -> None:
    norm = raw_name.replace("\\", "/")
    if not norm or norm.startswith("/") or ":" in norm.split("/")[0]:
        raise ValueError(f"Refusing archive '{label}': unsafe rooted or drive-qualified path '{raw_name}'.")
    parts = [p for p in norm.split("/") if p not in ("", ".")]
    if any(p == ".." for p in parts):
        raise ValueError(f"Refusing archive '{label}': path traversal entry '{raw_name}' is not allowed.")

try:
    entries = 0
    declared_total = 0
    actual_total = 0
    if archive_ext == "tar.gz":
        with tarfile.open(archive_file, mode="r:gz") as tf:
            while True:
                member = tf.next()
                if member is None:
                    break
                entries += 1
                if entries > max_entries:
                    raise ValueError(
                        f"Refusing archive '{label}': entry count exceeds {max_entries}-entry safety limit."
                    )
                check_member_path(member.name)
                if member.issym():
                    raise ValueError(
                        f"Refusing archive '{label}': unsafe symbolic link entry '{member.name}' -> '{member.linkname}'."
                    )
                if member.islnk():
                    raise ValueError(
                        f"Refusing archive '{label}': unsafe hard link entry '{member.name}' -> '{member.linkname}'."
                    )
                if member.isdev() or member.ischr() or member.isblk() or member.isfifo():
                    raise ValueError(f"Refusing archive '{label}': special device/FIFO entry '{member.name}'.")
                if not (member.isfile() or member.isdir()):
                    raise ValueError(
                        f"Refusing archive '{label}': unsupported non-regular entry '{member.name}'."
                    )
                if member.size < 0 or member.size > max_uncompressed:
                    raise ValueError(
                        f"Refusing archive '{label}': uncompressed payload exceeds {max_uncompressed}-byte safety limit."
                    )
                declared_total += member.size
                if declared_total > max_uncompressed:
                    raise ValueError(
                        f"Refusing archive '{label}': uncompressed payload ({declared_total} bytes) exceeds {max_uncompressed}-byte safety limit."
                    )
                if member.isfile():
                    fobj = tf.extractfile(member)
                    if fobj is not None:
                        while True:
                            chunk = fobj.read(65536)
                            if not chunk:
                                break
                            actual_total += len(chunk)
                            if actual_total > max_uncompressed:
                                raise ValueError(
                                    f"Refusing archive '{label}': decompressed stream exceeds {max_uncompressed}-byte safety limit."
                                )
    else:
        with zipfile.ZipFile(archive_file, mode="r") as zf:
            infos = zf.infolist()
            entries = len(infos)
            if entries > max_entries:
                raise ValueError(
                    f"Refusing archive '{label}': entry count ({entries}) exceeds {max_entries}-entry safety limit."
                )
            for info in infos:
                check_member_path(info.filename)
                unix_mode = (info.external_attr >> 16) & 0xF000
                if unix_mode == stat.S_IFLNK:
                    raise ValueError(
                        f"Refusing archive '{label}': unsafe symbolic link entry '{info.filename}'."
                    )
                if unix_mode not in (0, stat.S_IFREG, stat.S_IFDIR):
                    raise ValueError(
                        f"Refusing archive '{label}': special non-regular entry '{info.filename}'."
                    )
                if info.file_size < 0 or info.file_size > max_uncompressed:
                    raise ValueError(
                        f"Refusing archive '{label}': uncompressed payload exceeds {max_uncompressed}-byte safety limit."
                    )
                declared_total += info.file_size
                if declared_total > max_uncompressed:
                    raise ValueError(
                        f"Refusing archive '{label}': uncompressed payload ({declared_total} bytes) exceeds {max_uncompressed}-byte safety limit."
                    )
                if not info.is_dir():
                    with zf.open(info, mode="r") as fobj:
                        while True:
                            chunk = fobj.read(65536)
                            if not chunk:
                                break
                            actual_total += len(chunk)
                            if actual_total > max_uncompressed:
                                raise ValueError(
                                    f"Refusing archive '{label}': decompressed stream exceeds {max_uncompressed}-byte safety limit."
                                )
    if entries <= 0:
        raise ValueError(f"Refusing archive '{label}': archive contains 0 entries.")
except Exception as exc:
    sys.stderr.write(f"error: {exc}\n")
    sys.exit(1)
PY
    then
      exit 1
    fi
    return 0
  fi

  # POSIX no-python fallback: enforce entry-count, symlink/hardlink rejection, path-traversal, and streamed uncompressed byte caps before extracting.
  local entry_list="" entry_count=0 entry_line="" stream_cap=0 stream_bytes="" verbose_list="" verbose_line=""
  stream_cap=$((MAX_UNCOMPRESSED_BYTES + 1))
  if [ "$archive_ext" = "tar.gz" ]; then
    stream_bytes="$( (gzip -dc "$archive_file" 2>/dev/null || true) | head -c "$stream_cap" | wc -c | tr -d '[:space:]' )"
    if [ -z "$stream_bytes" ] || [ "$stream_bytes" -le 0 ]; then
      err "Refusing archive '${label}': invalid or empty gzip stream."
      exit 1
    fi
    if [ "$stream_bytes" -gt "$MAX_UNCOMPRESSED_BYTES" ]; then
      err "Refusing archive '${label}': decompressed tar stream exceeds ${MAX_UNCOMPRESSED_BYTES}-byte safety limit."
      exit 1
    fi
    if ! entry_list="$(tar -tzf "$archive_file" 2>/dev/null)"; then
      err "Refusing archive '${label}': failed to list tar.gz entries."
      exit 1
    fi
    if ! verbose_list="$(LC_ALL=C tar -tvzf "$archive_file" 2>/dev/null)"; then
      err "Refusing archive '${label}': failed to inspect tar.gz entry metadata."
      exit 1
    fi
    while IFS= read -r verbose_line; do
      [ -n "$verbose_line" ] || continue
      case "$verbose_line" in
        l*)
          err "Refusing archive '${label}': unsafe symbolic link entry in tar.gz (${verbose_line})."
          exit 1
          ;;
        h*)
          err "Refusing archive '${label}': unsafe hard link entry in tar.gz (${verbose_line})."
          exit 1
          ;;
        -*|d*)
          ;;
        *)
          err "Refusing archive '${label}': unsupported special or non-regular entry in tar.gz (${verbose_line})."
          exit 1
          ;;
      esac
    done <<EOF_TAR_VERBOSE
$verbose_list
EOF_TAR_VERBOSE
  else
    if ! entry_list="$(unzip -Z -1 "$archive_file" 2>/dev/null)"; then
      err "Refusing archive '${label}': failed to list zip entries."
      exit 1
    fi
    if ! verbose_list="$(LC_ALL=C unzip -Z "$archive_file" 2>/dev/null)"; then
      err "Refusing archive '${label}': failed to inspect zip entry metadata."
      exit 1
    fi
    while IFS= read -r verbose_line; do
      [ -n "$verbose_line" ] || continue
      case "$verbose_line" in
        l[-rwxstST][-rwxstST][-rwxstST][-rwxstST][-rwxstST][-rwxstST][-rwxstST][-rwxstST][-rwxstST][[:space:]]*)
          err "Refusing archive '${label}': unsafe symbolic link entry in zip (${verbose_line})."
          exit 1
          ;;
        [cbps][-rwxstST][-rwxstST][-rwxstST][-rwxstST][-rwxstST][-rwxstST][-rwxstST][-rwxstST][-rwxstST][[:space:]]*)
          err "Refusing archive '${label}': special device/FIFO/socket entry in zip (${verbose_line})."
          exit 1
          ;;
      esac
    done <<EOF_ZIP_VERBOSE
$verbose_list
EOF_ZIP_VERBOSE
    stream_bytes="$( (unzip -p "$archive_file" 2>/dev/null || true) | head -c "$stream_cap" | wc -c | tr -d '[:space:]' )"
    if [ -n "$stream_bytes" ] && [ "$stream_bytes" -gt "$MAX_UNCOMPRESSED_BYTES" ]; then
      err "Refusing archive '${label}': decompressed zip stream exceeds ${MAX_UNCOMPRESSED_BYTES}-byte safety limit."
      exit 1
    fi
  fi

  while IFS= read -r entry_line; do
    [ -n "$entry_line" ] || continue
    entry_count=$((entry_count + 1))
    if [ "$entry_count" -gt "$MAX_ARCHIVE_ENTRIES" ]; then
      err "Refusing archive '${label}': entry count exceeds ${MAX_ARCHIVE_ENTRIES}-entry safety limit."
      exit 1
    fi
    case "$entry_line" in
      /*|\\*|../*|*/../*|*/..|..|*:*)
        err "Refusing archive '${label}': unsafe path traversal or rooted entry '${entry_line}'."
        exit 1
        ;;
    esac
  done <<EOF_ENTRIES
$entry_list
EOF_ENTRIES

  if [ "$entry_count" -le 0 ]; then
    err "Refusing archive '${label}': archive contains 0 entries."
    exit 1
  fi
}

# If installing from a local offline --from-archive file, require an explicit caller trust pin
# (--sha256 or --checksums-url), a cryptographically verified local cosign bundle (.sig + .pem),
# or explicit --allow-unverified (SELFWARE_ALLOW_UNVERIFIED=1).
if [ -n "$FROM_ARCHIVE" ]; then
  if [ -L "$FROM_ARCHIVE" ]; then
    err "--from-archive must not be a symbolic link: $FROM_ARCHIVE"
    exit 1
  fi
  if [ ! -f "$FROM_ARCHIVE" ]; then
    err "--from-archive file does not exist or is not a regular file: $FROM_ARCHIVE"
    exit 1
  fi
  assert_compressed_archive_size "$FROM_ARCHIVE" "$FROM_ARCHIVE"
  CALLER_TRUST_PIN=0
  LOCAL_SIDECAR_PRESENT=0
  CHECKSUM_SOURCE=""
  if [ -n "$EXPECTED_SHA256" ]; then
    CHECKSUM_SOURCE="explicit --sha256"
    CALLER_TRUST_PIN=1
  elif [ -n "$CHECKSUMS_URL" ]; then
    CHECKSUMS_FILE="$TMP_DIR/explicit_checksums.txt"
    if ! curl -fsSL "$CHECKSUMS_URL" -o "$CHECKSUMS_FILE"; then
      err "Failed to download checksums from --checksums-url: $CHECKSUMS_URL"
      exit 1
    fi
    if ! EXPECTED_SHA256="$(parse_checksum_file "$CHECKSUMS_FILE" "$ASSET" 1)"; then
      err "Could not find valid SHA-256 entry for '${ASSET}' in ${CHECKSUMS_URL}"
      exit 1
    fi
    CHECKSUM_SOURCE="explicit --checksums-url (${CHECKSUMS_URL})"
    CALLER_TRUST_PIN=1
  elif [ -L "${FROM_ARCHIVE}.sha256" ]; then
    err "Refusing symbolic link local SHA-256 sidecar: ${FROM_ARCHIVE}.sha256"
    exit 1
  elif [ -f "${FROM_ARCHIVE}.sha256" ]; then
    LOCAL_SIDECAR_PRESENT=1
    if ! EXPECTED_SHA256="$(parse_checksum_file "${FROM_ARCHIVE}.sha256" "$ASSET" 1)"; then
      err "Could not parse valid SHA-256 entry for '${ASSET}' from local sidecar: ${FROM_ARCHIVE}.sha256"
      exit 1
    fi
    CHECKSUM_SOURCE="local sidecar (${FROM_ARCHIVE}.sha256)"
  fi

  ARCHIVE_PATH="$TMP_DIR/${ASSET}"
  cp "$FROM_ARCHIVE" "$ARCHIVE_PATH"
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

  COSIGN_VERIFIED=0
  LOCAL_SIG_SRC="${FROM_ARCHIVE}.sig"
  LOCAL_PEM_SRC="${FROM_ARCHIVE}.pem"
  if [ -L "$LOCAL_SIG_SRC" ] || [ -L "$LOCAL_PEM_SRC" ]; then
    err "Refusing symbolic link cosign sidecar alongside --from-archive: ${FROM_ARCHIVE}.sig/.pem"
    exit 1
  fi
  if [ -f "$LOCAL_SIG_SRC" ] && [ -f "$LOCAL_PEM_SRC" ]; then
    if [ "$ALLOW_UNVERIFIED_COSIGN" -eq 1 ]; then
      warn "Skipping local cosign signature verification because --allow-unverified-cosign was paired with explicit --sha256 (${EXPECTED_SHA256})."
    elif command -v "$COSIGN_BIN" >/dev/null 2>&1; then
      SIG_PATH="$TMP_DIR/${ASSET}.sig"
      PEM_PATH="$TMP_DIR/${ASSET}.pem"
      cp "$LOCAL_SIG_SRC" "$SIG_PATH"
      cp "$LOCAL_PEM_SRC" "$PEM_PATH"
      if [ ! -s "$SIG_PATH" ] || [ ! -s "$PEM_PATH" ]; then
        err "Empty local cosign signature or certificate sidecar (${LOCAL_SIG_SRC} / ${LOCAL_PEM_SRC}); refusing to extract unverified archive."
        exit 1
      fi
      if ! COSIGN_OUT="$("$COSIGN_BIN" verify-blob \
        --signature "$SIG_PATH" \
        --certificate "$PEM_PATH" \
        --certificate-oidc-issuer "$COSIGN_OIDC_ISSUER" \
        --certificate-identity-regexp "$COSIGN_IDENTITY_REGEXP" \
        "$ARCHIVE_PATH" 2>&1)"; then
        err "Cosign cryptographic signature verification failed for ${ASSET} (expected OIDC issuer '${COSIGN_OIDC_ISSUER}', identity '${COSIGN_IDENTITY_REGEXP}'): ${COSIGN_OUT}"
        exit 1
      fi
      COSIGN_VERIFIED=1
      printf 'Verified cosign keyless signature (%s)\n' "$REPO"
    fi
  fi

  if [ "$CALLER_TRUST_PIN" -ne 1 ] && [ "$COSIGN_VERIFIED" -ne 1 ]; then
    if [ "$ALLOW_UNVERIFIED" -eq 1 ]; then
      if [ "$LOCAL_SIDECAR_PRESENT" -eq 1 ]; then
        warn "Local sidecar (${FROM_ARCHIVE}.sha256) matched, but --from-archive '${ASSET}' has no caller-pinned --sha256/--checksums-url or verified cosign signature; proceeding unverified only because --allow-unverified was passed."
      else
        warn "Installing local --from-archive '${ASSET}' without SHA-256 trust pin or verified cosign signature; proceeding unverified only because --allow-unverified was passed."
      fi
    else
      if [ "$LOCAL_SIDECAR_PRESENT" -eq 1 ]; then
        err "Refusing to install local archive '${FROM_ARCHIVE}': unauthenticated local sidecar '${FROM_ARCHIVE}.sha256' is not an independent trust root without verified cosign '${FROM_ARCHIVE}.sig' + '${FROM_ARCHIVE}.pem'. Pass an explicit --sha256 <64-hex>, --checksums-url <URL>, stage valid .sig/.pem with cosign installed, or pass --allow-unverified."
      else
        err "Refusing to install unverified local archive '${FROM_ARCHIVE}' (--from-archive): no --sha256, --checksums-url, or verified cosign signature bundle (${FROM_ARCHIVE}.sig + ${FROM_ARCHIVE}.pem) was provided. Pass --sha256 <64-hex>, --checksums-url <URL>, or --allow-unverified."
      fi
      exit 1
    fi
  fi
else
  # Remote release install: query API if BASE_URL is not set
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
      err "No SHA-256 checksum found for ${ASSET} (checked --sha256, --checksums-url, sidecar/SHA256SUMS, and GitHub API digest). Refusing to install unverified archive; pass --sha256 <64-hex> (or --checksums-url <URL> when cosign is installed), or --allow-unverified."
      exit 1
    fi
  fi

  if [ "$ALLOW_UNVERIFIED_COSIGN" -eq 0 ] && [ "$CALLER_PINNED_SHA256" -eq 0 ] && [ "$ALLOW_UNVERIFIED" -eq 0 ] && ! command -v "$COSIGN_BIN" >/dev/null 2>&1; then
    print_missing_cosign_recovery
    exit 1
  fi

  ARCHIVE_PATH="$TMP_DIR/${ASSET}"
  printf 'Downloading %s...\n' "$ASSET_URL"
  if ! curl -fsSL --max-filesize "$MAX_ARCHIVE_BYTES" "$ASSET_URL" -o "$ARCHIVE_PATH"; then
    err "Failed to download archive from: $ASSET_URL (or archive exceeded ${MAX_ARCHIVE_BYTES}-byte safety limit)"
    exit 1
  fi
  assert_compressed_archive_size "$ARCHIVE_PATH" "$ASSET"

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

  # Cryptographic keyless cosign verification before extracting any remote archive.
  if [ "$ALLOW_UNVERIFIED_COSIGN" -eq 1 ]; then
    warn "Skipping cosign signature verification because --allow-unverified-cosign was paired with explicit --sha256 (${EXPECTED_SHA256})."
  elif command -v "$COSIGN_BIN" >/dev/null 2>&1; then
    SIG_URL="${ASSET_URL}.sig"
    PEM_URL="${ASSET_URL}.pem"
    SIG_PATH="$TMP_DIR/${ASSET}.sig"
    PEM_PATH="$TMP_DIR/${ASSET}.pem"
    if ! curl -fsSL "$SIG_URL" -o "$SIG_PATH" || [ ! -s "$SIG_PATH" ]; then
      err "Missing or empty cosign signature bundle (${SIG_URL}); refusing to extract unverified release archive."
      exit 1
    fi
    if ! curl -fsSL "$PEM_URL" -o "$PEM_PATH" || [ ! -s "$PEM_PATH" ]; then
      err "Missing or empty cosign keyless certificate (${PEM_URL}); refusing to extract unverified release archive."
      exit 1
    fi
    if ! COSIGN_OUT="$("$COSIGN_BIN" verify-blob \
      --signature "$SIG_PATH" \
      --certificate "$PEM_PATH" \
      --certificate-oidc-issuer "$COSIGN_OIDC_ISSUER" \
      --certificate-identity-regexp "$COSIGN_IDENTITY_REGEXP" \
      "$ARCHIVE_PATH" 2>&1)"; then
      err "Cosign cryptographic signature verification failed for ${ASSET} (expected OIDC issuer '${COSIGN_OIDC_ISSUER}', identity '${COSIGN_IDENTITY_REGEXP}'): ${COSIGN_OUT}"
      exit 1
    fi
    printf 'Verified cosign keyless signature (%s)\n' "$REPO"
  elif [ "$CALLER_PINNED_SHA256" -eq 1 ]; then
    warn "'${COSIGN_BIN}' is not installed; relying on explicit caller-pinned --sha256 (${EXPECTED_SHA256}). Install sigstore cosign for keyless OIDC signature verification."
  elif [ "$ALLOW_UNVERIFIED" -eq 1 ]; then
    warn "'${COSIGN_BIN}' is not installed; proceeding without cosign signature verification only because --allow-unverified was passed."
  else
    print_missing_cosign_recovery
    exit 1
  fi
fi

verify_archive_extraction_bounds "$ARCHIVE_PATH" "$ARCHIVE_EXT" "$ASSET"

STAGE_DIR="$TMP_DIR/stage"
mkdir -p "$STAGE_DIR"
if [ "$ARCHIVE_EXT" = "tar.gz" ]; then
  tar -xzf "$ARCHIVE_PATH" -C "$STAGE_DIR"
else
  unzip -q "$ARCHIVE_PATH" -d "$STAGE_DIR"
fi

if [ -L "$STAGE_DIR/selfware" ] || [ -L "$STAGE_DIR/bin" ] || [ -L "$STAGE_DIR/bin/llama-server" ] || [ -n "$(find "$STAGE_DIR" -type l 2>/dev/null)" ] || [ -n "$(find "$STAGE_DIR" -type f -links +1 2>/dev/null)" ]; then
  err "Extracted archive contains an unsafe symbolic or hard link."
  exit 1
fi

if [ ! -f "$STAGE_DIR/selfware" ]; then
  err "Extracted archive does not contain expected 'selfware' binary at archive root."
  exit 1
fi

if [ -L "$INSTALL_DIR" ]; then
  err "Refusing to install into symbolic link destination: $INSTALL_DIR"
  exit 1
fi
mkdir -p "$INSTALL_DIR"
if [ ! -d "$INSTALL_DIR" ] || [ -L "$INSTALL_DIR" ]; then
  err "Install destination is not a regular directory: $INSTALL_DIR"
  exit 1
fi
chmod u+rwx "$INSTALL_DIR" 2>/dev/null || true

# Stage-fsync-swap transaction without any empty-path window:
# 1. Snapshot existing live entries into .selfware-install-backup.$$ via hard links (leaving
#    every live binary/dir continuously populated at its installed path).
# 2. Copy new bundle into .selfware-install-stage.$$ inside $INSTALL_DIR, refuse symlinks,
#    chmod staged executables, and fsync all staged files/directories.
# 3. Atomically rename (`mv -f`) staged regular files directly over live files in one call
#    and swap pre-staged sibling directories (`bin`, `models`) without running `cp -R` across
#    an empty path.
# 4. Verify installed entries, fsync $INSTALL_DIR, and only then remove .selfware-install-backup.$$.
HAS_STAGED_BIN=0
if [ -e "$STAGE_DIR/bin" ]; then
  HAS_STAGED_BIN=1
fi
HAS_STAGED_MODELS=0
if [ -e "$STAGE_DIR/models" ]; then
  HAS_STAGED_MODELS=1
fi

BACKUP_DIR="${INSTALL_DIR}/.selfware-install-backup.$$"
DEST_STAGE_DIR="${INSTALL_DIR}/.selfware-install-stage.$$"
if [ -L "$BACKUP_DIR" ] || [ -e "$BACKUP_DIR" ] || [ -L "$DEST_STAGE_DIR" ] || [ -e "$DEST_STAGE_DIR" ]; then
  err "Refusing pre-existing install staging or backup path inside '${INSTALL_DIR}'."
  BACKUP_DIR=""
  DEST_STAGE_DIR=""
  exit 1
fi
BACKUP_MANIFEST="${TMP_DIR}/backup_manifest.lst"
CREATED_MANIFEST="${TMP_DIR}/created_manifest.lst"
: > "$BACKUP_MANIFEST"
: > "$CREATED_MANIFEST"
mkdir -p "$BACKUP_DIR"
mkdir -p "$DEST_STAGE_DIR"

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
  if [ -L "$existing_entry" ] || [ -e "$existing_entry" ]; then
    snapshot_backup_entry "$existing_entry" "${BACKUP_DIR}/${bundle_entry}"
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
    selfware|bin|models)
      continue
      ;;
  esac
  target_entry="${INSTALL_DIR}/${rel_entry}"
  if [ -L "$target_entry" ] || [ -e "$target_entry" ]; then
    snapshot_backup_entry "$target_entry" "${BACKUP_DIR}/${rel_entry}"
    printf '%s\n' "$rel_entry" >> "$BACKUP_MANIFEST"
  else
    printf '%s\n' "$rel_entry" >> "$CREATED_MANIFEST"
  fi
done <<EOF
$(cd "$STAGE_DIR" && find . -mindepth 1 -maxdepth 1)
EOF
fsync_tree "$BACKUP_DIR"

# Stage inside $INSTALL_DIR on the target filesystem, chmod, and fsync BEFORE touching live paths.
cp -R "$STAGE_DIR"/. "$DEST_STAGE_DIR"/
if [ -n "$(find "$DEST_STAGE_DIR" -type l 2>/dev/null)" ]; then
  err "Staged install bundle contains an unsafe symbolic link."
  exit 1
fi
chmod 0755 "$DEST_STAGE_DIR/selfware"
if [ -f "$DEST_STAGE_DIR/bin/llama-server" ]; then
  chmod 0755 "$DEST_STAGE_DIR/bin/llama-server"
fi
fsync_tree "$DEST_STAGE_DIR"

# Swap staged entries into place on the same filesystem without any empty-path window.
if [ -d "$INSTALL_DIR/selfware" ]; then
  if [ ! -L "$INSTALL_DIR/selfware" ]; then
    chmod_nosymlink_tree "$INSTALL_DIR/selfware"
  fi
  if try_atomic_exchange "$DEST_STAGE_DIR/selfware" "$INSTALL_DIR/selfware"; then
    mv "$DEST_STAGE_DIR/selfware" "${DEST_STAGE_DIR}/.old_selfware"
  else
    err "Cannot atomically replace directory '${INSTALL_DIR}/selfware' with regular file without atomic exchange support; leaving existing entry untouched."
    exit 1
  fi
else
  if [ -f "$INSTALL_DIR/selfware" ] && [ ! -L "$INSTALL_DIR/selfware" ]; then
    chmod u+w "$INSTALL_DIR/selfware" 2>/dev/null || true
  fi
  mv -f "$DEST_STAGE_DIR/selfware" "$INSTALL_DIR/selfware"
fi

SWAP_EXTRA_IDX=0
SWAP_HOLD_IDX=0
merge_staged_dir_in_place() {
  local staged_dir="$1"
  local live_dir="$2"
  local ref_dir="$3"
  local swap_old="$4"
  local child_name staged_sub live_sub ref_sub hold_sub
  mkdir -p "$swap_old"
  mkdir -p "$live_dir"
  chmod u+rwx "$live_dir" 2>/dev/null || true

  while IFS= read -r child_name; do
    child_name="${child_name#./}"
    [ -n "$child_name" ] || continue
    staged_sub="${staged_dir}/${child_name}"
    live_sub="${live_dir}/${child_name}"
    ref_sub="${ref_dir}/${child_name}"
    if [ -d "$staged_sub" ] && [ ! -L "$staged_sub" ]; then
      if [ ! -L "$live_sub" ] && [ ! -e "$live_sub" ]; then
        mv "$staged_sub" "$live_sub"
      elif [ -d "$live_sub" ] && [ ! -L "$live_sub" ]; then
        chmod_nosymlink_tree "$live_sub"
        if try_atomic_exchange "$staged_sub" "$live_sub"; then
          SWAP_HOLD_IDX=$((SWAP_HOLD_IDX + 1))
          hold_sub="${swap_old}/displaced_${SWAP_HOLD_IDX}"
          mv "$staged_sub" "$hold_sub"
        else
          merge_staged_dir_in_place "$staged_sub" "$live_sub" "$ref_sub" "$swap_old"
        fi
      else
        if [ ! -L "$live_sub" ] && [ -e "$live_sub" ]; then
          chmod_nosymlink_tree "$live_sub"
        fi
        if try_atomic_exchange "$staged_sub" "$live_sub"; then
          SWAP_HOLD_IDX=$((SWAP_HOLD_IDX + 1))
          hold_sub="${swap_old}/displaced_${SWAP_HOLD_IDX}"
          mv "$staged_sub" "$hold_sub"
        else
          err "Cannot atomically replace non-directory '${live_sub}' with directory without atomic exchange support; leaving existing entry untouched."
          exit 1
        fi
      fi
    elif [ -f "$staged_sub" ] && [ ! -L "$staged_sub" ]; then
      if [ -d "$live_sub" ]; then
        if [ ! -L "$live_sub" ]; then
          chmod_nosymlink_tree "$live_sub"
        fi
        if try_atomic_exchange "$staged_sub" "$live_sub"; then
          SWAP_HOLD_IDX=$((SWAP_HOLD_IDX + 1))
          hold_sub="${swap_old}/displaced_${SWAP_HOLD_IDX}"
          mv "$staged_sub" "$hold_sub"
        else
          err "Cannot atomically replace directory '${live_sub}' with regular file without atomic exchange support; leaving existing entry untouched."
          exit 1
        fi
      else
        if [ -f "$live_sub" ] && [ ! -L "$live_sub" ]; then
          chmod u+w "$live_sub" 2>/dev/null || true
        fi
        mv -f "$staged_sub" "$live_sub"
      fi
    fi
  done <<EOF_MERGE
$(cd "$staged_dir" && find . -mindepth 1 -maxdepth 1)
EOF_MERGE

  while IFS= read -r child_name; do
    child_name="${child_name#./}"
    [ -n "$child_name" ] || continue
    if [ ! -e "${ref_dir}/${child_name}" ] && [ ! -L "${ref_dir}/${child_name}" ]; then
      live_sub="${live_dir}/${child_name}"
      if [ -L "$live_sub" ] || [ -e "$live_sub" ]; then
        if [ -d "$live_sub" ] && [ ! -L "$live_sub" ]; then
          chmod_nosymlink_tree "$live_sub"
        fi
        SWAP_HOLD_IDX=$((SWAP_HOLD_IDX + 1))
        hold_sub="${swap_old}/stale_${SWAP_HOLD_IDX}"
        mv "$live_sub" "$hold_sub"
      fi
    fi
  done <<EOF_PRUNE
$(cd "$live_dir" && find . -mindepth 1 -maxdepth 1)
EOF_PRUNE
}

swap_staged_dir() {
  local dir_name="$1"
  local live_dir="${INSTALL_DIR}/${dir_name}"
  local staged_dir="${DEST_STAGE_DIR}/${dir_name}"
  local safe_tag=""
  local swap_old=""
  SWAP_EXTRA_IDX=$((SWAP_EXTRA_IDX + 1))
  safe_tag="$(printf '%s' "$dir_name" | tr '/' '_')"
  swap_old="${DEST_STAGE_DIR}/.old_dir_${SWAP_EXTRA_IDX}_${safe_tag}"
  if [ ! -L "$live_dir" ] && [ ! -e "$live_dir" ]; then
    mv "$staged_dir" "$live_dir"
    return 0
  fi
  if [ ! -L "$live_dir" ] && [ -e "$live_dir" ]; then
    chmod_nosymlink_tree "$live_dir"
  fi
  if try_atomic_exchange "$staged_dir" "$live_dir"; then
    mv "$staged_dir" "$swap_old"
    return 0
  fi
  if [ -d "$live_dir" ] && [ ! -L "$live_dir" ]; then
    merge_staged_dir_in_place "$staged_dir" "$live_dir" "${STAGE_DIR}/${dir_name}" "$swap_old"
    return 0
  fi
  err "Cannot atomically replace non-directory '${live_dir}' with directory '${dir_name}' without atomic exchange support; leaving existing entry untouched."
  exit 1
}

if [ "$HAS_STAGED_BIN" -eq 1 ]; then
  swap_staged_dir "bin"
fi
if [ "$HAS_STAGED_MODELS" -eq 1 ]; then
  swap_staged_dir "models"
fi

while IFS= read -r rel_entry; do
  rel_entry="${rel_entry#./}"
  [ -n "$rel_entry" ] || continue
  case "$rel_entry" in
    selfware|bin|models)
      continue
      ;;
  esac
  staged_item="${DEST_STAGE_DIR}/${rel_entry}"
  target_entry="${INSTALL_DIR}/${rel_entry}"
  target_parent="$(dirname "$target_entry")"
  if [ -L "$target_parent" ]; then
    err "Refusing to install through symbolic link parent directory: $target_parent"
    exit 1
  fi
  if [ -d "$STAGE_DIR/$rel_entry" ]; then
    swap_staged_dir "$rel_entry"
  else
    mkdir -p "$target_parent"
    if [ -d "$target_entry" ]; then
      if [ ! -L "$target_entry" ]; then
        chmod_nosymlink_tree "$target_entry"
      fi
      SWAP_EXTRA_IDX=$((SWAP_EXTRA_IDX + 1))
      if try_atomic_exchange "$staged_item" "$target_entry"; then
        mv "$staged_item" "${DEST_STAGE_DIR}/.old_extra_${SWAP_EXTRA_IDX}"
      else
        err "Cannot atomically replace directory '${target_entry}' with regular file '${rel_entry}' without atomic exchange support; leaving existing entry untouched."
        exit 1
      fi
    else
      if [ -f "$target_entry" ] && [ ! -L "$target_entry" ]; then
        chmod u+w "$target_entry" 2>/dev/null || true
      fi
      mv -f "$staged_item" "$target_entry"
    fi
  fi
done <<EOF
$(cd "$STAGE_DIR" && find . -mindepth 1 -maxdepth 1)
EOF

# Verify installed binary and every staged/replaced bundle entry BEFORE removing displaced .old_* or committing.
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
while IFS= read -r staged_rel; do
  staged_rel="${staged_rel#./}"
  [ -n "$staged_rel" ] || continue
  staged_src="${STAGE_DIR}/${staged_rel}"
  installed_dst="${INSTALL_DIR}/${staged_rel}"
  if [ -L "$installed_dst" ]; then
    err "Post-install verification failed: '${installed_dst}' is an unexpected symbolic link."
    exit 1
  fi
  if [ -d "$staged_src" ]; then
    if [ ! -d "$installed_dst" ]; then
      err "Post-install verification failed: directory '${installed_dst}' is missing."
      exit 1
    fi
    if [ -n "$(ls -A "$staged_src" 2>/dev/null)" ] && [ -z "$(ls -A "$installed_dst" 2>/dev/null)" ]; then
      err "Post-install verification failed: directory '${installed_dst}' is empty."
      exit 1
    fi
  elif [ -f "$staged_src" ]; then
    if [ ! -f "$installed_dst" ]; then
      err "Post-install verification failed: file '${installed_dst}' is missing."
      exit 1
    fi
    if [ -s "$staged_src" ] && [ ! -s "$installed_dst" ]; then
      err "Post-install verification failed: file '${installed_dst}' is empty."
      exit 1
    fi
    if command -v cmp >/dev/null 2>&1; then
      if ! cmp -s "$staged_src" "$installed_dst"; then
        err "Post-install verification failed: '${installed_dst}' does not match staged contents."
        exit 1
      fi
    elif [ "$(compute_sha256 "$staged_src")" != "$(compute_sha256 "$installed_dst")" ]; then
      err "Post-install verification failed: '${installed_dst}' checksum does not match staged contents."
      exit 1
    fi
  fi
done <<EOF
$(cd "$STAGE_DIR" && find . -mindepth 1)
EOF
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

fsync_path "$INSTALL_DIR"

ABS_INSTALL_DIR="$(cd "$INSTALL_DIR" && pwd -P)"
if [ -L "$BIN_DIR" ]; then
  err "Refusing symbolic link --bin-dir destination: $BIN_DIR"
  exit 1
fi
mkdir -p "$BIN_DIR"
ABS_BIN_DIR="$(cd "$BIN_DIR" && pwd -P)"

if [ "$ABS_BIN_DIR" != "$ABS_INSTALL_DIR" ]; then
  QUOTED_TARGET="$(sh_single_quote "${ABS_INSTALL_DIR}/selfware")"
  WRAPPER_PATH="${ABS_BIN_DIR}/selfware"
  if [ -e "$WRAPPER_PATH" ] || [ -L "$WRAPPER_PATH" ]; then
    WRAPPER_BACKUP="${TMP_DIR}/selfware.wrapper.bak"
    snapshot_backup_entry "$WRAPPER_PATH" "$WRAPPER_BACKUP"
    WRAPPER_HAD_EXISTING=1
  fi
  WRAPPER_STAGE="${ABS_BIN_DIR}/.selfware.wrapper.$$"
  if [ -L "$WRAPPER_STAGE" ] || [ -e "$WRAPPER_STAGE" ]; then
    err "Refusing pre-existing wrapper staging file: $WRAPPER_STAGE"
    WRAPPER_STAGE=""
    exit 1
  fi
  cat > "$WRAPPER_STAGE" <<EOF
#!/bin/sh
exec ${QUOTED_TARGET} "\$@"
EOF
  chmod 0755 "$WRAPPER_STAGE"
  fsync_path "$WRAPPER_STAGE" "$ABS_BIN_DIR"
  WRAPPER_TOUCHED=1
  if [ -d "$WRAPPER_PATH" ]; then
    if [ ! -L "$WRAPPER_PATH" ]; then
      chmod_nosymlink_tree "$WRAPPER_PATH"
    fi
    if ! try_atomic_exchange "$WRAPPER_STAGE" "$WRAPPER_PATH"; then
      err "Cannot atomically replace directory '${WRAPPER_PATH}' with wrapper executable without atomic exchange support; leaving existing entry untouched."
      exit 1
    fi
    rm -rf "$WRAPPER_STAGE" 2>/dev/null || true
  else
    if [ -f "$WRAPPER_PATH" ] && [ ! -L "$WRAPPER_PATH" ]; then
      chmod u+w "$WRAPPER_PATH" 2>/dev/null || true
    fi
    mv -f "$WRAPPER_STAGE" "$WRAPPER_PATH"
  fi
  WRAPPER_STAGE=""
  if [ -L "$WRAPPER_PATH" ] || [ ! -f "$WRAPPER_PATH" ] || [ ! -x "$WRAPPER_PATH" ]; then
    err "Post-install verification failed: wrapper '${WRAPPER_PATH}' is missing or not executable."
    exit 1
  fi
  fsync_path "$ABS_BIN_DIR" "$ABS_BIN_DIR"
fi

fsync_path "$INSTALL_DIR"
INSTALL_OK=1
if [ -n "$DEST_STAGE_DIR" ] && [ ! -L "$DEST_STAGE_DIR" ] && [ -d "$DEST_STAGE_DIR" ]; then
  chmod_nosymlink_tree "$DEST_STAGE_DIR"
  rm -rf "$DEST_STAGE_DIR"
fi
DEST_STAGE_DIR=""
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
