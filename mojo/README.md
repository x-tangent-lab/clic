# clic (Mojo)

Zero-dependency Mojo bindings for `clic` driven by compile-time struct reflection (`std.reflection`) and `libclic_ffi`: declare CLI arguments, environment variables, multi-format config files (TOML, JSON, YAML), and interactive prompts in one Mojo `struct`.

## Example

```mojo
import clic
from clic import (
    ClicCommand,
    ClicSubcommand,
    Command,
    Discover,
    Map,
    Opt,
    Secret,
    Subcommand,
    SubcommandInfo,
    Verbosity,
)


@fieldwise_init
struct Route(Copyable, Deinitable, Defaultable):
    var target: Opt[String, non_empty=True]  # declarative constraint
    var tls: Bool


@fieldwise_init
struct Serve(Copyable, Deinitable, Defaultable, ClicSubcommand):
    var port: Opt[UInt16, short="p", min=1, max=65535, default=UInt16(8080)]  # short flag, bounds, default
    var mode: Opt[String, choices="fast,safe", default="fast"]  # enum choices
    var routes: Opt[Map[Route], default_empty=True]  # named map of nested structs

    @staticmethod
    def clic_subcommand() -> SubcommandInfo:
        return SubcommandInfo(about="Run the server.")


@fieldwise_init
struct Status(Copyable, Deinitable, Defaultable, ClicSubcommand):
    @staticmethod
    def clic_subcommand() -> SubcommandInfo:
        return SubcommandInfo(about="Check service status.")


@fieldwise_init
struct Cli(Copyable, Deinitable, Defaultable, ClicCommand):
    var verbosity: Verbosity  # standard option pack (-v/-q/--verbosity)
    var token: Opt[Secret[String], env="API_TOKEN"]  # redacted secret bound to env
    var cmd: Subcommand[Serve, Status]  # typed subcommand dispatch

    @staticmethod
    def clic_command() -> Command:
        return Command(
            name="svc",
            version="1.0.0",
            about="Example service CLI.",
            discover=Discover(user=True, local=True),  # opt-in config discovery
        )


def main() raises:
    var cli = clic.parse[Cli]()
    if cli.cmd.is_a[Serve]():
        var serve = cli.cmd.get[Serve]()
        print(cli.verbosity.level, cli.token.value, serve.port.value, serve.mode.value)
```

```text
$ API_TOKEN=secret mojo -I mojo svc.mojo -vv serve -p 9000 --routes.web.target=127.0.0.1:80 --routes.web.tls=true
debug "<redacted>" 9000 fast
$ mojo -I mojo svc.mojo --print-default-config > svc.toml
$ mojo -I mojo svc.mojo --completions bash
```

## Build & test

```bash
cargo build -p clic-ffi --all-features
mojo -I mojo mojo/tests/test_clic.mojo
```
