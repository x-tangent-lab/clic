# clic (Python)

Zero-dependency Python bindings for `clic` backed by `libclic_ffi`: declare CLI arguments, environment variables, multi-format config files (TOML, JSON, YAML), and interactive prompts in one `@dataclass`.

## Example

```python
from dataclasses import dataclass, field
from typing import Annotated
import clic

@dataclass
class Route:
    target: Annotated[str, clic.opt(non_empty=True)]
    tls: bool = False

@dataclass
class Serve:
    """Run the server."""
    port: Annotated[int, clic.opt(short="p", min=1, max=65535)] = 8080
    routes: dict[str, Route] = field(default_factory=dict)

@dataclass
class Status:
    """Check service status."""

@clic.command(name="svc", version="1.0.0", discover=("user", "local"))
@dataclass(kw_only=True)
class Cli:
    """Example service CLI."""
    verbosity: Annotated[clic.Verbosity, clic.opt(flatten=True)] = field(
        default_factory=clic.Verbosity
    )
    token: Annotated[clic.Secret[str], clic.opt(env="API_TOKEN")]
    cmd: Annotated[Serve | Status, clic.opt(subcommand=True)]

if __name__ == "__main__":
    cli = Cli.parse()
    print(cli)
```

```text
$ API_TOKEN=secret python svc.py -vv serve -p 9000 --routes.web.target=127.0.0.1:80 --routes.web.tls=true
$ python svc.py --print-default-config > svc.toml
$ python svc.py --completions bash
```

## Build & test

```bash
cargo build -p clic-ffi --all-features
cd python && uv run --with pytest pytest -v
```
