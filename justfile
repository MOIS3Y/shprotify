set positional-arguments

run := "cargo run --locked -p shprotify -- --config dev/shprotify.toml"
bundle := "target/dev-web"

_default:
    @'{{ just_executable() }}' --list

# Prepare local storage and a config without replacing existing settings.
setup:
    @mkdir -p dev/music
    @if [ ! -e dev/shprotify.toml ] && [ ! -L dev/shprotify.toml ]; then \
        cp examples/development.toml dev/shprotify.toml && \
        echo "Created dev/shprotify.toml"; \
    fi

# Build Web and serve it alongside the API with Axum.
dev: setup web
    SHPROTIFY_WEB__ENABLED=true SHPROTIFY_WEB__DIRECTORY={{ bundle }}/public \
        {{ run }}

# Run the API alone, including when a local config enables Web.
server: setup
    SHPROTIFY_WEB__ENABLED=false {{ run }}

# Build a standalone debug Web bundle.
web: _dx
    dx bundle --package shprotify-web --web --locked --out-dir {{ bundle }}

# Serve Web with hot reload. Start just server in another terminal first.
dev-web: _dx
    # Proxy logs include the full URL, including playback tickets.
    DIOXUS_LOG="error,dx=info,dx::serve::proxy=off" \
    dx serve --package shprotify-web --web --locked \
        --addr 127.0.0.1 --port 8080 --open false

# Serve the docs with hot reload. Install dependencies on first use.
docs:
    @if [ ! -x docs/node_modules/.bin/vitepress ]; then \
        npm --prefix docs ci --ignore-scripts; \
    fi
    npm --prefix docs run dev

# Run a server CLI command against the development database.
cli +args: setup
    @{{ run }} "$@"

# Create a new administrator and prompt for a password.
admin name="admin": setup
    @{{ run }} user create --name "$1" > /dev/null
    @{{ run }} user password --name "$1"
    @{{ run }} user role --name "$1" --role admin

# Validate shared and browser translation catalogs.
check-translations:
    cargo test --locked -p shprotify-i18n
    cargo test --locked -p shprotify-web i18n::

# Run all workspace tests, including HTTP integration tests.
test:
    cargo test --locked --workspace --all-targets

# Check formatting and lint all native targets.
check:
    cargo fmt --all -- --check
    cargo clippy --locked --workspace --all-targets -- -D warnings

# Lint browser-only code with the WebAssembly target.
check-web:
    cargo clippy --locked -p shprotify-web \
        --target wasm32-unknown-unknown -- -D warnings

# Format all Rust crates.
fmt:
    cargo fmt --all

# Deno also installs a command named dx.
_dx:
    @dx --version 2>/dev/null | grep -qi '^dioxus ' || { \
        echo 'Install dioxus-cli and put its dx before Deno in PATH.' >&2; \
        exit 1; \
    }
