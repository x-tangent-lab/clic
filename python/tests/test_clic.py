"""End-to-end tests for Python `clic` bindings backed by `libclic_ffi`."""

from __future__ import annotations

from dataclasses import dataclass, field
from enum import Enum
import pathlib
from typing import Annotated

import pytest

import clic
from clic import (
    ClicError,
    Color,
    Exit,
    Format,
    LogLevel,
    Meta,
    Path,
    Run,
    Secret,
    Verbosity,
    Written,
    exit as clic_exit,
    ordered,
)


class Mode(Enum):
    FAST = "fast"
    SAFE = "safe"


@dataclass
class Route:
    target: Annotated[str, clic.opt(non_empty=True)]
    tls: bool = False


@dataclass
class Serve:
    """Run the server."""

    port: Annotated[int, clic.opt(short="p", min=1, max=65535, bits="u16")] = 8080
    mode: Mode = Mode.FAST
    routes: dict[str, Route] = field(default_factory=dict)
    order: list[str] | None = None
    root: Path | None = None


@dataclass
class Status:
    """Check service status."""


@clic.command(
    name="svc",
    version="1.0.0",
    discover=("local",),
    meta=Meta(prefix=True, unset="clear"),
)
@dataclass(kw_only=True)
class ServiceCli:
    """Example service CLI."""

    verbosity: Annotated[Verbosity, clic.opt(flatten=True)] = field(
        default_factory=Verbosity
    )
    color: Annotated[Color, clic.opt(flatten=True)] = Color.AUTO
    fmt: Annotated[Format, clic.opt(flatten=True)] = Format.TEXT
    token: Annotated[Secret[str], clic.opt(env="API_TOKEN", doc="API access token")]
    unset: str | None = None
    cmd: Annotated[Serve | Status, clic.opt(subcommand=True)]


def test_full_pipeline_layers_packs_secrets_paths_and_meta_actions(
    tmp_path: pathlib.Path,
) -> None:
    sub_dir = tmp_path / "cfg"
    sub_dir.mkdir()
    (tmp_path / "svc.toml").write_text(
        '[serve]\nport = 7000\norder = ["api", "web"]\n'
        '[serve.routes.web]\ntarget = "127.0.0.1:80"\n'
        '[serve.routes.old]\ntarget = "127.0.0.1:1"\n',
        encoding="utf-8",
    )
    (sub_dir / "override.json").write_text(
        '{"serve": {"root": "public", "mode": "safe"}}\n',
        encoding="utf-8",
    )

    out = ServiceCli.parse_with(
        [
            "-c",
            "cfg/override.json",
            "-vv",
            "--color",
            "always",
            "--format",
            "json",
            "--unset",
            "draft",
            "serve",
            "--routes.web.tls=true",
            "--clear",
            "routes.old",
        ],
        {
            "API_TOKEN": "top-secret",
            "SVC_SERVE__ROUTES__API__TARGET": "127.0.0.1:9000",
            "SVC_SERVE__PROT": "9999",
        },
        cwd=tmp_path,
    )
    assert isinstance(out, Run)
    cli = out.value
    assert cli.verbosity == Verbosity(LogLevel.DEBUG)
    assert cli.color is Color.ALWAYS
    assert cli.fmt is Format.JSON
    assert cli.token.expose() == "top-secret"
    assert repr(cli.token) == '"<redacted>"'
    assert str(cli.token) == "<redacted>"
    assert cli.unset == "draft"
    assert len(out.warnings) == 1
    assert "SVC_SERVE__PORT" in out.warnings[0]

    assert isinstance(cli.cmd, Serve)
    assert cli.cmd.port == 7000
    assert cli.cmd.mode is Mode.SAFE
    assert cli.cmd.root == Path(sub_dir / "public")
    routes = ordered(cli.cmd.routes, cli.cmd.order)
    assert [r.target for r in routes] == ["127.0.0.1:9000", "127.0.0.1:80"]
    assert routes[1].tls is True

    # Built-in meta-actions honor `meta(prefix=True, unset="clear")`.
    help_out = ServiceCli.parse_with(["--help"], {}, cwd=tmp_path)
    assert isinstance(help_out, Exit)
    assert help_out.code == clic_exit.OK
    assert "--clear <path>" in help_out.stdout
    assert "--clic-print-config" in help_out.stdout

    print_out = ServiceCli.parse_with(
        ["--clic-print-config", "serve"],
        {"API_TOKEN": "top-secret"},
        cwd=tmp_path,
    )
    assert isinstance(print_out, Exit)
    assert 'token = "<redacted>"' in print_out.stdout
    assert "top-secret" not in print_out.stdout

    tpl_out = ServiceCli.parse_with(["--clic-print-default-config"], {}, cwd=tmp_path)
    assert isinstance(tpl_out, Exit)
    assert "[serve]" in tpl_out.stdout

    comp_out = ServiceCli.parse_with(["--clic-completions", "bash"], {}, cwd=tmp_path)
    assert isinstance(comp_out, Exit)
    assert "complete -F _svc_completions svc" in comp_out.stdout

    # Secret passed on CLI is rejected without leaking the secret value.
    with pytest.raises(ClicError) as exc_info:
        ServiceCli.parse_with(
            ["--token=NEVER_LEAK_THIS", "status"], {}, cwd=tmp_path
        )
    assert exc_info.value.kind == "operation"
    assert "NEVER_LEAK_THIS" not in str(exc_info.value)


def test_overrides_bare_and_both_syntaxes() -> None:
    @clic.command(name="kv", overrides="bare")
    @dataclass
    class BareTool:
        port: Annotated[int, clic.opt(short="p", bits="u16")] = 8080
        unset: str | None = None
        help: bool = False
        tags: list[str] = field(default_factory=list)
        routes: dict[str, Route] = field(default_factory=dict)
        target: Annotated[str | None, clic.opt(positional=True)] = None

    out = BareTool.parse_from(
        [
            "port=9000",
            "unset=user-val",
            "help=true",
            "tags=a",
            "tags=b",
            'routes."api.v1".target=10.0.0.1:443',
            "https://example.com/?a=1",
        ]
    )
    assert isinstance(out, Run)
    assert out.value.port == 9000
    assert out.value.unset == "user-val"
    assert out.value.help is True
    assert out.value.tags == ["a", "b"]
    assert out.value.routes["api.v1"].target == "10.0.0.1:443"
    assert out.value.target == "https://example.com/?a=1"

    # `--port` is rejected with a hint to use `port=<value>`.
    with pytest.raises(ClicError) as exc_info:
        BareTool.parse_from(["--port", "80"])
    assert exc_info.value.kind == "usage"
    assert exc_info.value.exit_code == clic_exit.USAGE
    assert "port=<value>" in str(exc_info.value)

    # `overrides="both"` accepts both flags and bare assignments, falling unknown `k=v` to positionals.
    @clic.command(name="both", overrides="both")
    @dataclass
    class BothTool:
        port: int = 8080
        routes: dict[str, Route] = field(default_factory=dict)
        extra: Annotated[list[str], clic.opt(positional=True)] = field(
            default_factory=list
        )

    both_out = BothTool.parse_from(
        ["--port", "3000", "routes.web.target=127.0.0.1:80", "foo=bar"]
    )
    assert isinstance(both_out, Run)
    assert both_out.value.port == 3000
    assert both_out.value.routes["web"].target == "127.0.0.1:80"
    assert both_out.value.extra == ["foo=bar"]


def test_flattened_structs_written_tuples_prompts_and_direct_validate(
    tmp_path: pathlib.Path,
) -> None:
    def must_be_even(n: int) -> None:
        if n % 2 != 0:
            raise ValueError(f"{n} must be even")

    @dataclass
    class Auth:
        token: str | None = None
        refresh: Annotated[bool, clic.opt(requires="token")] = False

    @clic.command(name="wiz", interactive=True)
    @dataclass
    class Wizard:
        workers: Annotated[int, clic.opt(min=2, max=16, validate=must_be_even)]
        pin: Annotated[Secret[int], clic.opt(min=100)]
        alpha: Annotated[str | None, clic.opt(conflicts_with="beta")] = None
        beta: str | None = None
        auth: Annotated[Auth, clic.opt(flatten=True)] = field(default_factory=Auth)
        note: Written | None = None
        pair: tuple[str, int] = ("a", 1)
        routes: dict[str, Route] = field(default_factory=dict)

    # 1. Mock interactive prompts re-prompt on invalid bounds (`99` -> `4`) and collect secrets.
    prompted = Wizard.parse_with(
        ["--note", "hello.txt", "--pair", '["x", 2]'],
        {},
        cwd=tmp_path,
        mock_prompts=["99", "4", "4242"],
    )
    assert isinstance(prompted, Run)
    assert prompted.value.workers == 4
    assert prompted.value.pin.expose() == 4242
    assert prompted.value.note == Written(text="hello.txt", folder=tmp_path)
    assert prompted.value.pair == ("x", 2)

    # 2. Python custom `validate` runs during `parse_from` too.
    with pytest.raises(ClicError) as exc_info:
        Wizard.parse_with(
            ["--workers", "5"], {"WIZ_PIN": "4242"}, cwd=tmp_path
        )
    assert exc_info.value.kind == "validation"
    assert "5 must be even" in str(exc_info.value)

    # 3. Direct Python instantiation + `.validate()` checks both Rust declarative
    #    constraints/relations and Python custom validators, redacting secrets.
    valid = Wizard(
        workers=4,
        pin=Secret(4242),
        alpha="a",
        beta=None,
        auth=Auth(token="tok", refresh=True),
        routes={"web": Route(target="127.0.0.1:80")},
    )
    valid.validate()

    invalid = Wizard(
        workers=17,
        pin=Secret(42),
        alpha="a",
        beta="b",
        auth=Auth(token=None, refresh=True),
        routes={"web": Route(target="")},
    )
    with pytest.raises(ClicError) as val_err:
        invalid.validate()
    rendered = str(val_err.value)
    assert val_err.value.kind == "validation"
    assert "42" not in rendered, f"secret leaked: {rendered}"
    for expected in [
        "value 17 must be at most 16",
        "17 must be even",
        "value must be at least 100",
        "`alpha` cannot be used together with `beta`",
        "`refresh` requires `token` to be set",
        "value must not be empty",
    ]:
        assert expected in rendered, f"missing `{expected}` in:\n{rendered}"


def test_ordered_helper_matches_rust_behavior() -> None:
    mapping = {"web": 1, "api": 2, "admin": 3}
    assert ordered(mapping, ["api", "web"]) == [2, 1]
    assert ordered({"only": 9}, None) == [9]

    with pytest.raises(ClicError) as err:
        ordered(mapping, None)
    assert err.value.kind == "order"

    with pytest.raises(ClicError) as dup:
        ordered(mapping, ["web", "web"])
    assert dup.value.kind == "order"


def test_nested_subcommands_yaml_and_schema_collision_checks(
    tmp_path: pathlib.Path,
) -> None:
    @clic.subcommand(name="run-migration")
    @dataclass
    class Migrate:
        dry_run: bool = False
        steps: int = 1

    @dataclass
    class Db:
        action: Annotated[Migrate, clic.opt(subcommand=True)]

    @clic.command(name="dbctl", version="1.0.0")
    @dataclass
    class DbCli:
        cmd: Annotated[Db, clic.opt(subcommand=True)]

    cfg = tmp_path / "db.yaml"
    cfg.write_text("db:\n  run_migration:\n    steps: 3\n", encoding="utf-8")

    out = DbCli.parse_with(
        ["-c", "db.yaml", "db", "run-migration", "--dry-run"],
        {},
        cwd=tmp_path,
    )
    assert isinstance(out, Run)
    assert out.value.cmd.action == Migrate(dry_run=True, steps=3)

    # Duplicate/colliding built-in flag is caught immediately by clic schema validation.
    @clic.command(name="bad")
    @dataclass
    class BadCli:
        config: str = "x"

    with pytest.raises(ClicError) as err:
        BadCli.parse_from([])
    assert err.value.kind == "usage"
    assert "collides with built-in `--config`" in str(err.value)


def test_process_entrypoint_stdout_stderr_and_exit_codes() -> None:
    import os
    import subprocess
    import sys

    script = (
        "from dataclasses import dataclass\n"
        "from typing import Annotated\n"
        "import clic\n"
        "@clic.command(name='echo', version='1.0.0')\n"
        "@dataclass\n"
        "class Echo:\n"
        "    port: Annotated[int, clic.opt(short='p', min=1)] = 8080\n"
        "    msg: str = 'hi'\n"
        "args = Echo.parse()\n"
        "print(f'{args.port}:{args.msg}')\n"
    )
    env = {**os.environ, "ECHO_MSG": "hello"}

    ok = subprocess.run(
        [sys.executable, "-c", script, "-p", "9000"],
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )
    assert ok.returncode == clic_exit.OK
    assert ok.stdout.strip() == "9000:hello"

    ver = subprocess.run(
        [sys.executable, "-c", script, "--version"],
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )
    assert ver.returncode == clic_exit.OK
    assert ver.stdout == "echo 1.0.0\n"

    bad = subprocess.run(
        [sys.executable, "-c", script, "--prot", "9000"],
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )
    assert bad.returncode == clic_exit.USAGE
    assert "did you mean `--port`" in bad.stderr

