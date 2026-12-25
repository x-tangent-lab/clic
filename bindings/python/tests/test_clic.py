"""End-to-end tests for Python `clic` bindings backed by `libclic_ffi`."""

from __future__ import annotations

from dataclasses import dataclass, field
from enum import Enum
import os
import pathlib
import subprocess
import sys
from typing import Annotated, Any

import pytest

import clic
from clic import (
    ClicError,
    Color,
    Exit,
    Format,
    LogLevel,
    Meta,
    ParseOptions,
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

    # Standard packs auto-flatten without needing `Annotated[..., clic.opt(flatten=True)]`.
    verbosity: Verbosity = field(default_factory=Verbosity)
    color: Color = Color.AUTO
    fmt: Format = Format.TEXT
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

    out = ServiceCli.parse_from(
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
    assert cli.verbosity.level > LogLevel.INFO
    assert cli.color is Color.ALWAYS
    assert cli.color.use_color(False) is True
    assert cli.fmt is Format.JSON
    assert cli.token.expose() == "top-secret"
    assert repr(cli.token) == '"<redacted>"'
    assert str(cli.token) == "<redacted>"
    assert cli.unset == "draft"
    assert len(out.warnings) == 1
    assert out.warnings[0].kind == "unknown_env"
    assert out.warnings[0].origin == "env SVC_SERVE__PROT"
    assert "SVC_SERVE__PORT" in out.warnings[0].message
    assert "SVC_SERVE__PORT" in str(out.warnings[0])

    assert isinstance(cli.cmd, Serve)
    assert cli.cmd.port == 7000
    assert cli.cmd.mode is Mode.SAFE
    assert cli.cmd.root == Path(sub_dir / "public")
    routes = ordered(cli.cmd.routes, cli.cmd.order)
    assert [r.target for r in routes] == ["127.0.0.1:9000", "127.0.0.1:80"]
    assert routes[1].tls is True

    help_out = ServiceCli.parse_from(["--help"], {}, cwd=tmp_path)
    assert isinstance(help_out, Exit)
    assert help_out.code == clic_exit.OK
    assert "--clear <path>" in help_out.stdout
    assert "--clic-print-config" in help_out.stdout

    print_out = ServiceCli.parse_from(
        ["--clic-print-config", "serve"],
        {"API_TOKEN": "top-secret"},
        cwd=tmp_path,
    )
    assert isinstance(print_out, Exit)
    assert 'token = "<redacted>"' in print_out.stdout
    assert "top-secret" not in print_out.stdout

    tpl_out = ServiceCli.parse_from(["--clic-print-default-config"], {}, cwd=tmp_path)
    assert isinstance(tpl_out, Exit)
    assert "[serve]" in tpl_out.stdout

    comp_out = ServiceCli.parse_from(["--clic-completions", "bash"], {}, cwd=tmp_path)
    assert isinstance(comp_out, Exit)
    assert "complete -F _svc_completions svc" in comp_out.stdout

    with pytest.raises(ClicError) as exc_info:
        ServiceCli.parse_from(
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

    with pytest.raises(ClicError) as exc_info:
        BareTool.parse_from(["--port", "80"])
    assert exc_info.value.kind == "usage"
    assert exc_info.value.exit_code == clic_exit.USAGE
    assert "port=<value>" in str(exc_info.value)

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

def test_flattened_structs_written_tuples_custom_hooks_and_direct_validate(
    tmp_path: pathlib.Path,
) -> None:
    def must_be_even(n: int) -> None:
        if n % 2 != 0:
            raise ValueError(f"{n} must be even")

    class KvFormat:
        def extensions(self) -> tuple[str, ...]:
            return ("kv",)

        def parse(self, text: str, *, name: str = "") -> dict[str, str]:
            out: dict[str, str] = {}
            for line in text.splitlines():
                stripped = line.strip()
                if stripped and "=" in stripped:
                    k, v = stripped.split("=", 1)
                    out[k.strip()] = v.strip()
            return out

    class RecordingPrompter:
        def __init__(self, answers: list[str]) -> None:
            self._answers = list(answers)
            self.errors: list[str] = []
            self.secret_prompts: list[str] = []

        def is_interactive(self) -> bool:
            return True

        def prompt_line(self, prompt: str) -> str | None:
            return self._answers.pop(0) if self._answers else None

        def prompt_secret(self, prompt: str) -> str | None:
            self.secret_prompts.append(prompt)
            return self._answers.pop(0) if self._answers else None

        def report_error(self, message: str) -> None:
            self.errors.append(message)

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
        root: Path | None = None
        pair: tuple[str, int] = ("a", 1)
        routes: dict[str, Route] = field(default_factory=dict)

    cfg_dir = tmp_path / "cfg"
    cfg_dir.mkdir()
    (cfg_dir / "base.kv").write_text("root = data\n", encoding="utf-8")

    prompter = RecordingPrompter(["99", "5", "4", "4242"])
    opts = (
        ParseOptions()
        .with_cwd(tmp_path)
        .with_format(KvFormat())
        .with_prompter(prompter)
    )
    prompted = Wizard.parse_from(
        ["-c", "cfg/base.kv", "--note", "hello.txt", "--pair", '["x", 2]'],
        {},
        options=opts,
    )
    assert isinstance(prompted, Run)
    assert prompted.value.workers == 4
    assert prompted.value.pin.expose() == 4242
    assert prompted.value.root == Path(cfg_dir / "data")
    assert prompted.value.note == Written(text="hello.txt", folder=tmp_path)
    assert prompted.value.pair == ("x", 2)
    assert len(prompter.errors) == 2
    assert "at most 16" in prompter.errors[0]
    assert "5 must be even" in prompter.errors[1]
    assert len(prompter.secret_prompts) == 1

    with pytest.raises(ClicError) as exc_info:
        Wizard.parse_from(
            ["--workers", "5"], {"WIZ_PIN": "4242"}, cwd=tmp_path
        )
    assert exc_info.value.kind == "validation"
    assert "5 must be even" in str(exc_info.value)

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

def test_value_enums_with_unit_newtype_and_struct_payloads(
    tmp_path: pathlib.Path,
) -> None:
    @dataclass
    class Local:
        """Run locally."""

    @clic.variant(newtype=True)
    @dataclass
    class Remote:
        """Connect to remote URL."""

        url: Annotated[str, clic.opt(non_empty=True)]

    @dataclass
    class Ssh:
        """Connect over SSH."""

        host: Annotated[str, clic.opt(non_empty=True)]
        port: Annotated[int, clic.opt(min=1, max=65535)] = 22

    @clic.command(name="deploy")
    @dataclass
    class Deploy:
        target: Local | Remote | Ssh = field(default_factory=Local)

    u_out = Deploy.parse_from(["--target", "local"])
    assert isinstance(u_out, Run)
    assert u_out.value.target == Local()

    r_out = Deploy.parse_from(["--target", '{ remote = "https://api.example.com" }'])
    assert isinstance(r_out, Run)
    assert r_out.value.target == Remote(url="https://api.example.com")

    (tmp_path / "deploy.toml").write_text(
        '[target.ssh]\nhost = "prod.internal"\nport = 2222\n', encoding="utf-8"
    )
    s_out = Deploy.parse_from(["-c", "deploy.toml"], cwd=tmp_path)
    assert isinstance(s_out, Run)
    assert s_out.value.target == Ssh(host="prod.internal", port=2222)

    Deploy(target=Ssh(host="ok", port=22)).validate()
    with pytest.raises(ClicError) as bad_val:
        Deploy(target=Ssh(host="", port=0)).validate()
    assert "value must not be empty" in str(bad_val.value)
    assert "at least 1" in str(bad_val.value)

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

    out = DbCli.parse_from(
        ["-c", "db.yaml", "db", "run-migration", "--dry-run"],
        {},
        cwd=tmp_path,
    )
    assert isinstance(out, Run)
    assert out.value.cmd.action == Migrate(dry_run=True, steps=3)

    with pytest.raises(ClicError) as err:

        @clic.command(name="bad")
        @dataclass
        class BadCli:
            config: str = "x"

    assert err.value.kind == "usage"
    assert "collides with built-in `--config`" in str(err.value)

def test_process_entrypoint_and_readme_example(tmp_path: pathlib.Path) -> None:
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
    assert "Usage: echo [OPTIONS]" in bad.stderr
    assert "For more information, try 'echo --help'." in bad.stderr
    assert "Built-in options:" not in bad.stderr

    bad_val = subprocess.run(
        [sys.executable, "-c", script, "-p", "0"],
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )
    assert bad_val.returncode == clic_exit.ERROR
    assert "Usage:" not in bad_val.stderr

    readme_path = pathlib.Path(__file__).resolve().parents[1] / "README.md"
    readme = readme_path.read_text(encoding="utf-8")
    marker = "```python\n"
    blocks = [chunk.split("\n```", 1)[0] for chunk in readme.split(marker)[1:]]
    assert len(blocks) == 2

    example_file = tmp_path / "svc.py"
    example_file.write_text(blocks[0] + "\n", encoding="utf-8")

    ex_run = subprocess.run(
        [
            sys.executable,
            str(example_file),
            "-vv",
            "serve",
            "-p",
            "9000",
            "--mode",
            "safe",
            "--routes.web.target=127.0.0.1:80",
        ],
        env={**os.environ, "API_TOKEN": "secret"},
        capture_output=True,
        text=True,
        check=False,
    )
    assert ex_run.returncode == clic_exit.OK, ex_run.stderr
    assert ex_run.stdout.strip() == "debug <redacted> 9000 safe"

    example2 = tmp_path / "job.py"
    example2.write_text(
        blocks[1]
        + "\njob = Job(workers=4, target=Ssh(host='box', port=22))\n"
        + "job.validate()\n"
        + "print(job.target.host)\n",
        encoding="utf-8",
    )
    ex2_run = subprocess.run(
        [sys.executable, str(example2)],
        env=os.environ,
        capture_output=True,
        text=True,
        check=False,
    )
    assert ex2_run.returncode == clic_exit.OK, ex2_run.stderr
    assert ex2_run.stdout.strip() == "box"

def test_source_controls_and_remaps(tmp_path: pathlib.Path) -> None:
    @clic.command(name="nocfg", no_config=True)
    @dataclass
    class NoCfg:
        config: Annotated[str, clic.opt(short="c")] = "default"

    out = NoCfg.parse_from(["-c", "mine"])
    assert isinstance(out, Run)
    assert out.value.config == "mine"

    @clic.command(name="locked", no_cli=True, no_config=True, no_env=True, env_prefix="LCK")
    @dataclass
    class Locked:
        cli_ok: Annotated[str, clic.opt(cli=True)] = "a"
        cfg_ok: Annotated[str, clic.opt(config=True)] = "b"
        env_ok: Annotated[str, clic.opt(env=True)] = "c"
        combo: Annotated[str, clic.opt(no_cli=True, no_config=True)] = "d"

    cfg_file = tmp_path / "locked.toml"
    cfg_file.write_text('cfg_ok = "from-toml"\n', encoding="utf-8")
    out2 = Locked.parse_from(
        ["-c", str(cfg_file), "--cli-ok", "from-cli"],
        {"LCK_ENV_OK": "from-env", "LCK_COMBO": "combo-env"},
    )
    assert isinstance(out2, Run)
    assert out2.value.cli_ok == "from-cli"
    assert out2.value.cfg_ok == "from-toml"
    assert out2.value.env_ok == "from-env"
    assert out2.value.combo == "d"  # LCK_COMBO ignored because root no_env without env=True

    with pytest.raises(ClicError) as bad_cli:
        Locked.parse_from(["--cfg-ok", "nope"])
    assert bad_cli.value.kind == "usage"

    bad_cfg = tmp_path / "bad.toml"
    bad_cfg.write_text('cli_ok = "nope"\ncombo = "nope"\n', encoding="utf-8")
    with pytest.raises(ClicError) as bad_file:
        Locked.parse_from(["-c", str(bad_cfg)])
    assert bad_file.value.kind == "operation"

    @dataclass
    class Fwd:
        listen: str = "0.0.0.0:0"
        to: str = "127.0.0.1:80"

    @dataclass
    class Other:
        host: str = "localhost"

    @clic.command(
        name="proxy",
        remaps=[
            clic.Remap("forwards.web.to", "to", short="t", exclusive=True),
            clic.Remap("forwards.{1}.{2}", "other.{2}.{1}"),
        ],
    )
    @dataclass
    class Proxy:
        forwards: dict[str, Fwd] = field(default_factory=dict)
        other: Other = field(default_factory=Other)

    res = Proxy.parse_from(
        ["-t", "10.0.0.1:80", "--other.listen.api", "0.0.0.0:9000", "--other.host", "edge"]
    )
    assert isinstance(res, Run)
    assert res.value.forwards["web"].to == "10.0.0.1:80"
    assert res.value.forwards["api"].listen == "0.0.0.0:9000"
    assert res.value.other.host == "edge"

    with pytest.raises(ClicError) as excl:
        Proxy.parse_from(["--forwards.web.to", "nope"])
    assert excl.value.kind == "usage"
    assert "--to" in excl.value.message

    @dataclass
    class BadOther:
        to: str = ""

    with pytest.raises(ClicError) as col:

        @clic.command(
            name="badproxy",
            remaps=[clic.Remap("forwards.{1}.{2}", "other.{2}.{1}")],
        )
        @dataclass
        class BadProxy:
            forwards: dict[str, Fwd] = field(default_factory=dict)
            other: BadOther = field(default_factory=BadOther)

    assert col.value.kind == "usage"
    assert "other.to" in col.value.message

    res_dot = Proxy.parse_from(
        ["--to=10.0.0.1:80", '--forwards."a\\"b.c".to=10.0.0.9:80']
    )
    assert isinstance(res_dot, Run)
    assert res_dot.value.forwards["web"].to == "10.0.0.1:80"
    assert res_dot.value.forwards['a"b.c'].to == "10.0.0.9:80"
    assert res_dot.value.other.host == "localhost"

    for fmt, ext in [("toml", "toml"), ("json", "json")]:
        printed = Proxy.parse_from(["--to=10.0.0.1:80", "--print-config", fmt])
        assert isinstance(printed, Exit)
        assert printed.code == 0
        assert '= "default"' not in printed.stdout
        assert ': "default"' not in printed.stdout
        rt_file = tmp_path / f"rt.{ext}"
        rt_file.write_text(printed.stdout, encoding="utf-8")
        reloaded = Proxy.parse_from(["-c", str(rt_file)])
        assert isinstance(reloaded, Run)
        assert reloaded.value.forwards["web"].to == "10.0.0.1:80"
        assert reloaded.value.other.host == "localhost"

    @clic.command(name="secpy", redacted="__MASK__")
    @dataclass(kw_only=True)
    class SecApp:
        verbosity: clic.Verbosity = field(default_factory=clic.Verbosity)
        ephemeral: Annotated[str | None, clic.opt(no_config=True)] = None
        token: Annotated[clic.Secret[str], clic.opt(env="SECPY_TOKEN")]

    for fmt, ext in [("toml", "toml"), ("json", "json")]:
        out = SecApp.parse_from(
            ["-vv", "--ephemeral=tmp", "--print-config", fmt],
            env=[("SECPY_TOKEN", "<redacted>")],
        )
        assert isinstance(out, Exit)
        assert out.code == 0
        assert "verbose =" not in out.stdout and '"verbose"' not in out.stdout
        assert "ephemeral" not in out.stdout
        assert "__MASK__" in out.stdout
        assert "<redacted>" not in out.stdout

        sec_file = tmp_path / f"sec.{ext}"
        sec_file.write_text(out.stdout, encoding="utf-8")

        with pytest.raises(ClicError) as placeholder_err:
            SecApp.parse_from(["-c", str(sec_file)])
        assert placeholder_err.value.kind == "validation"
        assert "__MASK__" in placeholder_err.value.message

        reloaded_sec = SecApp.parse_from(
            ["-c", str(sec_file)],
            env=[("SECPY_TOKEN", "<redacted>")],
        )
        assert isinstance(reloaded_sec, Run)
        assert reloaded_sec.value.token.expose() == "<redacted>"
        assert reloaded_sec.value.ephemeral is None

    with pytest.raises(ClicError) as bad_red_err:

        @clic.command(name="badred", redacted="")
        @dataclass
        class BadRedacted:
            name: str = "ok"

    assert bad_red_err.value.kind == "usage"
    assert "redacted" in bad_red_err.value.message

def test_kebab_case_matches_shared_corpus() -> None:
    from clic.schema import to_kebab_case

    corpus = pathlib.Path(__file__).resolve().parents[3] / "crates" / "clic" / "tests" / "kebab_cases.tsv"
    count = 0
    for line in corpus.read_text(encoding="utf-8").splitlines():
        if "\t" not in line:
            continue
        raw, expected = line.split("\t", 1)
        actual = to_kebab_case(raw)
        assert actual == expected, f"raw={raw!r}"
        assert to_kebab_case(actual) == actual
        count += 1
    assert count >= 10

def test_process_parse_survives_non_utf8_env_var() -> None:
    script = (
        "from dataclasses import dataclass\n"
        "import clic\n"
        "@clic.command(name='echo')\n"
        "@dataclass\n"
        "class Echo:\n"
        "    msg: str = 'default'\n"
        "args = Echo.parse()\n"
        "print(args.msg)\n"
    )
    env = dict(os.environb)
    env[b"UNRELATED_BINARY"] = b"\xff\xfe"
    env[b"ECHO_MSG"] = b"ok-utf8"
    proc = subprocess.run(
        [sys.executable, "-c", script],
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )
    assert proc.returncode == 0, proc.stderr
    assert proc.stdout.strip() == "ok-utf8"

def test_ffi_loader_ignores_cwd_and_ancestor_targets(tmp_path: pathlib.Path) -> None:
    import shutil

    from clic.ffi import _find_library, _lib_filenames

    real_lib = _find_library()
    lib_name = _lib_filenames()[0]

    pkg_parent = tmp_path / "workspace" / "sub" / "pkg"
    shutil.copytree(pathlib.Path(__file__).resolve().parents[1] / "src" / "clic", pkg_parent / "clic")
    for dummy_dir in (
        tmp_path / "workspace" / "target" / "release",
        tmp_path / "workspace" / "target" / "debug",
        tmp_path / "cwd" / "target" / "release",
    ):
        dummy_dir.mkdir(parents=True, exist_ok=True)
        (dummy_dir / lib_name).write_bytes(b"not a real library")

    cwd = tmp_path / "cwd"
    env = {k: v for k, v in os.environ.items() if k != "CLIC_FFI_LIB"}
    env["PYTHONPATH"] = str(pkg_parent)
    probe = (
        "from dataclasses import dataclass\n"
        "import clic\n"
        "@clic.command(name='p')\n"
        "@dataclass\n"
        "class P:\n"
        "    n: int = 1\n"
        "print(P.parse_from(['--n', '5']).value.n)\n"
    )
    proc_fail = subprocess.run(
        [sys.executable, "-c", probe],
        cwd=cwd,
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )
    assert proc_fail.returncode != 0
    assert "FileNotFoundError" in proc_fail.stderr

    shutil.copy2(real_lib, pkg_parent / "clic" / lib_name)
    proc_ok = subprocess.run(
        [sys.executable, "-c", probe],
        cwd=cwd,
        env=env,
        capture_output=True,
        text=True,
        check=False,
    )
    assert proc_ok.returncode == 0, proc_ok.stderr
    assert proc_ok.stdout.strip() == "5"

def test_python_parity_exit_codes_defaults_flatten_and_base_exception() -> None:
    assert clic_exit.exited(0) == 0
    assert clic_exit.exited(42) == 42
    assert clic_exit.exited(255) == 255
    assert clic_exit.exited(-1) == 255
    assert clic_exit.exited(256) == 255
    assert clic_exit.signaled(2) == 130
    assert clic_exit.signaled(127) == 255
    assert clic_exit.signaled(128) == 255
    assert clic_exit.signaled(0) == 255
    assert clic_exit.signaled(-9) == 255

    @dataclass
    class Net:
        host: str = "127.0.0.1"
        port: int = 8080

    @dataclass
    class Ping:
        count: int = 3

    @dataclass
    class Pong:
        pass

    @clic.command(name="defs")
    @dataclass
    class DefaultedApp:
        verbosity: Verbosity = Verbosity(LogLevel.DEBUG)
        color: Color = Color.ALWAYS
        fmt: Format = Format.JSON
        net: Annotated[Net, clic.opt(flatten=True)] = field(
            default_factory=lambda: Net(host="0.0.0.0", port=9000)
        )
        cmd: Annotated[Ping | Pong, clic.opt(subcommand=True)] = field(
            default_factory=lambda: Ping(count=5)
        )

    out = DefaultedApp.parse_from([])
    assert isinstance(out, Run)
    assert out.value.verbosity == Verbosity(LogLevel.DEBUG)
    assert out.value.color is Color.ALWAYS
    assert out.value.fmt is Format.JSON
    assert out.value.net == Net(host="0.0.0.0", port=9000)
    assert out.value.cmd == Ping(count=5)

    overridden = DefaultedApp.parse_from(["-q", "--port", "7000", "pong"])
    assert isinstance(overridden, Run)
    assert overridden.value.verbosity == Verbosity(LogLevel.QUIET)
    assert overridden.value.net == Net(host="0.0.0.0", port=7000)
    assert overridden.value.cmd == Pong()

    bad_defs: list[tuple[type[Any], Any]] = [
        (int, "8080"),
        (int, True),
        (bool, 1),
        (str, None),
        (list[int], "abc"),
        (Mode, "fast"),
        (Secret[str], "plain"),
        (Verbosity, "debug"),
    ]
    for ann, bad_val in bad_defs:
        with pytest.raises(TypeError, match="expected|default"):
            cls = dataclass(
                type("BadDef", (), {"__annotations__": {"x": ann}, "x": bad_val})
            )
            clic.command(name="baddef")(cls)

    @clic.subcommand(no_cli=True)
    @dataclass
    class Restricted:
        hidden_from_cli: str = "init"
        exposed: Annotated[str, clic.opt(cli=True)] = "ok"

    @clic.command(name="flatnocli")
    @dataclass
    class FlatNoCli:
        inner: Annotated[Restricted, clic.opt(flatten=True)] = field(
            default_factory=Restricted
        )

    ok_flat = FlatNoCli.parse_from(["--exposed", "yes"])
    assert isinstance(ok_flat, Run)
    assert ok_flat.value.inner == Restricted(hidden_from_cli="init", exposed="yes")

    with pytest.raises(ClicError) as flat_err:
        FlatNoCli.parse_from(["--hidden-from-cli", "nope"])
    assert flat_err.value.kind == "usage"

    class AbortValidation(BaseException):
        pass

    def explode(_val: int) -> None:
        raise AbortValidation("stop now")

    @clic.command(name="boom")
    @dataclass
    class BoomApp:
        n: Annotated[int, clic.opt(validate=explode)] = 1

    with pytest.raises(AbortValidation, match="stop now"):
        BoomApp.parse_from(["--n", "2"])

    with pytest.raises(AbortValidation, match="stop now"):
        BoomApp(n=2).validate()

def test_python_helper_methods_and_parse_options(tmp_path: pathlib.Path) -> None:
    sec = Secret("tok")
    assert sec.into_inner() == "tok"
    p = Path(tmp_path / "sub")
    assert p.as_path() == tmp_path / "sub"
    w = Written(text="rel.txt", folder=tmp_path)
    assert w.resolve() == tmp_path / "rel.txt"

    sys_dir = tmp_path / "etc"
    (sys_dir / "helperapp").mkdir(parents=True)
    (sys_dir / "helperapp" / "config.toml").write_text('host = "sys.local"\n', encoding="utf-8")

    @clic.command(name="helperapp", discover=("system",), interactive=True)
    @dataclass
    class HelperCli:
        user: str
        host: str = "default"

    opts = (
        ParseOptions()
        .with_cwd(tmp_path)
        .with_system_config_dir(sys_dir)
        .with_mock_prompts(["alice"])
    )
    out = HelperCli.parse_from([], {}, options=opts)
    assert isinstance(out, Run)
    assert out.value == HelperCli(user="alice", host="sys.local")

    with pytest.raises(ClicError) as err:
        HelperCli.parse_from(["--hsot", "x"], {})
    assert err.value.issues
    formatted = str(err.value.issues[0])
    assert "unknown" in formatted
    assert "--host" in formatted

def test_container_no_config_opt_in_across_maps_structs_and_enums(
    tmp_path: pathlib.Path,
) -> None:
    @dataclass
    class OptRoute:
        target: Annotated[str, clic.opt(config=True)] = "127.0.0.1:80"
        tls: bool = False

    @dataclass
    class LocalTarget:
        pass

    @dataclass
    class SshTarget:
        host: Annotated[str, clic.opt(config=True)] = "bastion"
        port: int = 22

    @clic.command(name="softpy", no_config=True)
    @dataclass
    class SoftPy:
        routes: dict[str, OptRoute] = field(default_factory=dict)
        endpoint: LocalTarget | SshTarget = field(default_factory=LocalTarget)
        locked: Annotated[dict[str, OptRoute], clic.opt(no_config=True)] = field(
            default_factory=dict
        )

    ok_cfg = tmp_path / "ok.toml"
    ok_cfg.write_text(
        '[routes.web]\ntarget = "10.0.0.1:80"\n\n[endpoint.ssh-target]\nhost = "prod"\n',
        encoding="utf-8",
    )
    out = SoftPy.parse_from(
        [
            "-c",
            str(ok_cfg),
            "--routes.web.tls=true",
            "--endpoint.ssh-target.port=2222",
            "--locked.admin.target=127.0.0.1:9000",
        ]
    )
    assert isinstance(out, Run)
    assert out.value.routes["web"] == OptRoute(target="10.0.0.1:80", tls=True)
    assert out.value.endpoint == SshTarget(host="prod", port=2222)
    assert out.value.locked["admin"] == OptRoute(target="127.0.0.1:9000", tls=False)

    printed = SoftPy.parse_from(
        [
            "-c",
            str(ok_cfg),
            "--routes.web.tls=true",
            "--endpoint.ssh-target.port=2222",
            "--locked.admin.target=127.0.0.1:9000",
            "--print-config",
            "toml",
        ]
    )
    assert isinstance(printed, Exit)
    assert "10.0.0.1:80" in printed.stdout
    assert "prod" in printed.stdout
    assert "tls" not in printed.stdout
    assert "2222" not in printed.stdout
    assert "locked" not in printed.stdout

    rt_cfg = tmp_path / "rt.toml"
    rt_cfg.write_text(printed.stdout, encoding="utf-8")
    reloaded = SoftPy.parse_from(["-c", str(rt_cfg)])
    assert isinstance(reloaded, Run)
    assert reloaded.value.routes["web"] == OptRoute(target="10.0.0.1:80", tls=False)
    assert reloaded.value.endpoint == SshTarget(host="prod", port=22)
    assert reloaded.value.locked == {}

    for bad_text in (
        '[routes.web]\ntarget = "10.0.0.1:80"\ntls = true\n',
        '[endpoint.ssh-target]\nhost = "prod"\nport = 2222\n',
        'endpoint = "local-target"\n',
        '[endpoint.local-target]\n',
        '[locked.web]\ntarget = "10.0.0.1:80"\n',
    ):
        bad_cfg = tmp_path / "bad.toml"
        bad_cfg.write_text(bad_text, encoding="utf-8")
        with pytest.raises(ClicError) as bad_err:
            SoftPy.parse_from(["-c", str(bad_cfg)])
        assert bad_err.value.kind == "operation", bad_text

def test_usage_error_help_nested_subcommands_and_process_stderr() -> None:
    @dataclass
    class Add:
        """Add an entry."""

        name: Annotated[str, clic.opt(positional=True)]

    @dataclass
    class Remove:
        """Remove an entry."""

        count: Annotated[int, clic.opt(min=1)] = 1

    @clic.subcommand(name="items")
    @dataclass
    class Items:
        """Manage items."""

        action: Annotated[Add | Remove, clic.opt(subcommand=True)]

    @clic.command(name="pytool")
    @dataclass
    class PyTool:
        cmd: Annotated[Items, clic.opt(subcommand=True)]

    items_help = PyTool.parse_from(["items", "--help"])
    assert isinstance(items_help, Exit)

    with pytest.raises(ClicError) as missing:
        PyTool.parse_from(["items"])
    assert missing.value.exit_code == clic_exit.USAGE
    assert missing.value.help == items_help.stdout
    assert "Usage:" not in str(missing.value)

    with pytest.raises(ClicError) as unknown:
        PyTool.parse_from(["items", "bogus"])
    assert unknown.value.exit_code == clic_exit.USAGE
    assert unknown.value.help == items_help.stdout

    with pytest.raises(ClicError) as typo:
        PyTool.parse_from(["items", "remove", "--cuont", "2"])
    assert typo.value.exit_code == clic_exit.USAGE
    assert typo.value.help == (
        "Usage: pytool items remove [OPTIONS]\n\n"
        "For more information, try 'pytool items remove --help'.\n"
    )

    with pytest.raises(ClicError) as bad_val:
        PyTool.parse_from(["items", "remove", "--count", "0"])
    assert bad_val.value.kind == "validation"
    assert bad_val.value.help is None

    script = (
        "from dataclasses import dataclass\n"
        "from typing import Annotated\n"
        "import clic\n"
        "@dataclass\nclass Add:\n    name: Annotated[str, clic.opt(positional=True)]\n"
        "@dataclass\nclass ListCmd:\n    pass\n"
        "@clic.subcommand(name='items')\n@dataclass\nclass Items:\n"
        "    action: Annotated[Add | ListCmd, clic.opt(subcommand=True)]\n"
        "@clic.command(name='pytool')\n@dataclass\nclass PyTool:\n"
        "    cmd: Annotated[Items, clic.opt(subcommand=True)]\n"
        "PyTool.parse()\n"
    )
    proc = subprocess.run(
        [sys.executable, "-c", script, "items"],
        capture_output=True,
        text=True,
        check=False,
    )
    assert proc.returncode == clic_exit.USAGE
    assert proc.stderr.startswith("error: `items`: missing required subcommand")
    assert "\n\npytool items\n" in proc.stderr
    assert "Commands:" in proc.stderr

def test_no_negate_dotted_bools_inline_merge_and_inactive_subcommand() -> None:
    @dataclass
    class Nested:
        host: str = "localhost"
        tls: bool = False

    @dataclass
    class Serve:
        port: int = 8080

    @dataclass
    class Status:
        pass

    @clic.command(name="pypr12")
    @dataclass
    class App:
        proxy: Annotated[bool, clic.opt(no_negate=True)] = False
        no_proxy: str | None = None
        no_cache: Annotated[bool, clic.opt(no_negate=True)] = False
        nested: Nested = field(default_factory=Nested)
        tag: Annotated[str | None, clic.opt(conflicts_with="other")] = None
        other: str | None = None
        cmd: Annotated[Serve | Status | None, clic.opt(subcommand=True)] = None

    res = App.parse_from(
        [
            "--proxy",
            "--no-proxy",
            "local",
            "--no-cache",
            "--nested.host=db",
            "--nested={ tls = true }",
            "status",
        ]
    )
    assert isinstance(res, Run)
    assert res.value.proxy is True
    assert res.value.no_proxy == "local"
    assert res.value.no_cache is True
    assert res.value.nested == Nested(host="db", tls=True)
    assert isinstance(res.value.cmd, Status)

    bare = App.parse_from(["--nested.tls"])
    assert isinstance(bare, Run)
    assert bare.value.nested.tls is True
    neg = App.parse_from(["--nested.tls", "--no-nested.tls"])
    assert isinstance(neg, Run)
    assert neg.value.nested.tls is False

    with pytest.raises(ClicError) as bad_neg:
        App.parse_from(["--no-no-cache"])
    assert bad_neg.value.kind == "usage"

    with pytest.raises(ClicError) as bad_sub:
        App.parse_from(["--serve.port=9000", "status"])
    assert bad_sub.value.kind == "usage"

    with pytest.raises(ClicError) as bad_rel:
        App.parse_from(["--tag", "false", "--other", "x"])
    assert bad_rel.value.kind == "validation"

    with pytest.raises(ClicError) as bad_schema:

        @clic.command(name="badnoneg")
        @dataclass
        class BadNoNeg:
            name: Annotated[str, clic.opt(no_negate=True)] = "x"

    assert bad_schema.value.kind == "usage"

    @clic.subcommand(remaps=(clic.Remap("port", "p"),))
    @dataclass
    class BadNestedRemap:
        port: int = 8080

    with pytest.raises(ClicError) as bad_nested:

        @clic.command(name="badnested")
        @dataclass
        class BadNestedApp:
            inner: BadNestedRemap = field(default_factory=BadNestedRemap)

    assert bad_nested.value.kind == "usage"

def test_compound_secret_defaults_and_fail_closed_prompt_secret() -> None:
    @clic.command(name="pysec13", redacted="__MASK__", interactive=True)
    @dataclass
    class PySecApp:
        tokens: list[Secret[str]] = field(
            default_factory=lambda: [Secret("CANARY_PY_LIST")]
        )
        keys: dict[str, Secret[str]] = field(
            default_factory=lambda: {"prod": Secret("CANARY_PY_MAP")}
        )
        empty_tokens: list[Secret[str]] = field(default_factory=list)
        password: Secret[str] = field(default=Secret("init"))

    help_out = PySecApp.parse_from(["--help"])
    assert isinstance(help_out, Exit)
    assert "CANARY_PY_LIST" not in help_out.stdout
    assert "CANARY_PY_MAP" not in help_out.stdout
    assert "__MASK__" in help_out.stdout

    for fmt in ("toml", "json"):
        def_out = PySecApp.parse_from(["--print-default-config", fmt])
        assert isinstance(def_out, Exit)
        assert "CANARY_PY_LIST" not in def_out.stdout
        assert "CANARY_PY_MAP" not in def_out.stdout

    @clic.command(name="pysecprompt", interactive=True)
    @dataclass
    class NeedSecret:
        secret: Secret[str]

    class LineOnlyPrompter:
        def __init__(self) -> None:
            self.called_line = False

        def is_interactive(self) -> bool:
            return True

        def prompt_line(self, prompt: str) -> str | None:
            self.called_line = True
            return "leaked"

    prompter = LineOnlyPrompter()
    with pytest.raises(ClicError) as sec_err:
        NeedSecret.parse_from([], prompter=prompter)  # type: ignore[arg-type]
    assert sec_err.value.kind == "io"
    assert "secret prompting is not supported" in sec_err.value.message
    assert prompter.called_line is False

def test_compiled_schema_floats_defaults_no_config_and_prompting(
    tmp_path: pathlib.Path,
) -> None:
    import math

    class Mode(Enum):
        FAST = "fast"
        SAFE = "safe"

    @clic.subcommand(no_config=True)
    @dataclass
    class FlatNoCfg:
        secret_flag: str = "init"

    @dataclass
    class LocalTarget:
        pass

    @dataclass
    class SshTarget:
        host: str
        port: int = 22

    @clic.command(name="pypr14", interactive=True)
    @dataclass
    class PyPr14:
        ratio: float = 1.5
        opt_ratio: Annotated[float | None, clic.opt(min=0.0)] = None
        flat: Annotated[FlatNoCfg, clic.opt(flatten=True)] = field(
            default_factory=FlatNoCfg
        )
        tags: list[str] = field(default_factory=lambda: ["alpha", "beta"])
        pair: tuple[str, int] = ("k", 7)
        target: LocalTarget | SshTarget = field(
            default_factory=lambda: SshTarget(host="prod", port=22)
        )
        port: Annotated[int, clic.opt(bits="u16")] = 8080
        modes: list[Mode] = field(default_factory=lambda: [Mode.FAST])

    res_inf = PyPr14.parse_from(["--ratio=inf"])
    assert isinstance(res_inf, Run)
    assert math.isinf(res_inf.value.ratio) and res_inf.value.ratio > 0

    res_ninf = PyPr14.parse_from(["--ratio=-inf"])
    assert isinstance(res_ninf, Run)
    assert math.isinf(res_ninf.value.ratio) and res_ninf.value.ratio < 0

    res_nan = PyPr14.parse_from(["--ratio=nan"])
    assert isinstance(res_nan, Run)
    assert math.isnan(res_nan.value.ratio)
    assert res_nan.value.opt_ratio is None

    PyPr14(ratio=float("nan"), opt_ratio=float("inf")).validate()
    with pytest.raises(ClicError) as nan_err:
        PyPr14(opt_ratio=float("nan")).validate()
    assert nan_err.value.kind == "validation"

    cfg = tmp_path / "bad.toml"
    cfg.write_text('secret_flag = "from-file"\n', encoding="utf-8")
    with pytest.raises(ClicError) as nocfg_err:
        PyPr14.parse_from(["-c", str(cfg)])
    assert nocfg_err.value.kind == "operation"

    for fmt in ("toml", "json"):
        tpl = PyPr14.parse_from(["--print-default-config", fmt])
        assert isinstance(tpl, Exit)
        assert "alpha" in tpl.stdout and "beta" in tpl.stdout
        assert "prod" in tpl.stdout and "22" in tpl.stdout

    @clic.command(name="pyprompt14", interactive=True)
    @dataclass
    class PromptApp:
        port: Annotated[int, clic.opt(bits="u16")]
        modes: list[Mode]

    prompted = PromptApp.parse_from(
        [],
        mock_prompts=["70000", "-1", "443", "fast,bogus", "fast,safe"],
    )
    assert isinstance(prompted, Run)
    assert prompted.value.port == 443
    assert prompted.value.modes == [Mode.FAST, Mode.SAFE]

def test_custom_leaf_parser_hook() -> None:
    from datetime import timedelta

    calls: list[str] = []

    def parse_dur(raw: str) -> timedelta:
        calls.append(raw)
        if raw.endswith("s"):
            return timedelta(seconds=int(raw[:-1]))
        if raw.endswith("m"):
            return timedelta(minutes=int(raw[:-1]))
        raise ValueError(f"bad duration `{raw}`: expected `<n>s` or `<n>m`")

    def check_max(d: timedelta) -> str | None:
        if d > timedelta(hours=1):
            return "duration cannot exceed 1h"
        return None

    @clic.command(name="pypr21", interactive=True)
    @dataclass
    class CustomApp:
        timeout: Annotated[timedelta, clic.opt(parse=parse_dur, validate=check_max)] = (
            timedelta(seconds=30)
        )
        windows: Annotated[list[timedelta], clic.opt(parse=parse_dur, non_empty=True)] = (
            field(default_factory=lambda: [timedelta(seconds=5)])
        )
        per_host: Annotated[dict[str, timedelta], clic.opt(parse=parse_dur)] = field(
            default_factory=dict
        )
        secret_dur: Annotated[Secret[timedelta] | None, clic.opt(parse=parse_dur)] = None

    d1 = CustomApp.parse_from([])
    assert isinstance(d1, Run)
    assert d1.value.timeout == timedelta(seconds=30)
    assert d1.value.windows == [timedelta(seconds=5)]
    d1.value.windows.append(timedelta(seconds=99))
    d2 = CustomApp.parse_from([])
    assert isinstance(d2, Run)
    assert d2.value.windows == [timedelta(seconds=5)]

    calls.clear()
    res = CustomApp.parse_from(
        ["--timeout=2m", "--windows=10s", "--windows=20s", "--per-host.api=5s"],
        {"PYPR21_SECRET_DUR": "45s"},
    )
    assert isinstance(res, Run)
    assert res.value.timeout == timedelta(minutes=2)
    assert res.value.windows == [timedelta(seconds=10), timedelta(seconds=20)]
    assert res.value.per_host == {"api": timedelta(seconds=5)}
    assert res.value.secret_dur is not None
    assert res.value.secret_dur.expose() == timedelta(seconds=45)
    assert calls == ["2m", "10s", "20s", "5s", "45s"]

    with pytest.raises(ClicError) as too_long:
        CustomApp.parse_from(["--timeout=120m"])
    assert too_long.value.kind == "validation"
    assert "exceed 1h" in too_long.value.message

    CustomApp(timeout=timedelta(seconds=60)).validate()
    with pytest.raises(ClicError) as direct_err:
        CustomApp(timeout=timedelta(hours=2)).validate()
    assert direct_err.value.kind == "validation"
    assert "exceed 1h" in direct_err.value.message

    with pytest.raises(ClicError) as sec_err:
        CustomApp.parse_from([], {"PYPR21_SECRET_DUR": "PY_SECRET_CANARY"})
    assert sec_err.value.kind == "deserialize"
    assert "PY_SECRET_CANARY" not in sec_err.value.message

    help_out = CustomApp.parse_from(["--help"])
    assert isinstance(help_out, Exit)
    assert "--timeout <timedelta>" in help_out.stdout
    assert "0:00:30" in help_out.stdout
    assert "__clic_def__" not in help_out.stdout

    @clic.command(name="pypr21prompt", interactive=True)
    @dataclass
    class PromptCustomPy:
        timeout: Annotated[timedelta, clic.opt(parse=parse_dur)]

    prompted = PromptCustomPy.parse_from([], mock_prompts=["bogus", "15s"])
    assert isinstance(prompted, Run)
    assert prompted.value.timeout == timedelta(seconds=15)

    with pytest.raises(ValueError):

        @clic.command(name="badparse")
        @dataclass
        class BadParseCount:
            n: Annotated[int, clic.opt(count=True, parse=int)] = 0

def test_container_validators_deprecations_and_hidden_remaps(
    tmp_path: pathlib.Path,
) -> None:
    def check_range(r: Any) -> str | None:
        return "lo must be <= hi" if r.lo > r.hi else None

    def check_flat(f: Any) -> str | None:
        return "min_w must be <= max_w" if f.min_w > f.max_w else None

    def check_sub(s: Any) -> str | None:
        return "unlucky worker count" if s.workers == 13 else None

    def check_variant(v: Any) -> str | None:
        return "interval must be > 0" if v.value <= 0 else None

    def check_root_sub(app: Any) -> str | None:
        if app.port == 9999 and isinstance(app.cmd, OldServe):
            return "port 9999 forbidden with old-serve"
        return None

    def check_root_port(app: Any) -> str | None:
        if app.port == 6666:
            return "port 6666 reserved"
        return None

    @clic.subcommand(validate=check_range)
    @dataclass
    class RangeCfg:
        lo: int = 1
        hi: int = 10

    @clic.subcommand(validate=check_flat)
    @dataclass
    class FlatCfg:
        min_w: int = 1
        max_w: int = 4

    @clic.subcommand(deprecated="use serve", validate=check_sub)
    @dataclass
    class OldServe:
        workers: int = 2

    @clic.variant(newtype=True, validate=check_variant)
    @dataclass
    class Every:
        value: int

    @clic.variant(deprecated="use every")
    @dataclass
    class LegacySched:
        pass

    @clic.command(
        name="pypr22",
        validate=[check_root_sub, check_root_port],
        remaps=[
            clic.Remap("port", "legacy-port", hidden=True, deprecated="use --port"),
        ],
    )
    @dataclass
    class PyPr22:
        port: int = 8080
        old_host: Annotated[str | None, clic.opt(deprecated="use --port")] = None
        old_secret: Annotated[Secret[str] | None, clic.opt(deprecated=True)] = None
        range: RangeCfg = field(default_factory=RangeCfg)
        flat: Annotated[FlatCfg, clic.opt(flatten=True)] = field(
            default_factory=FlatCfg
        )
        sched: Every | LegacySched = field(default_factory=lambda: Every(value=10))
        cmd: Annotated[OldServe | None, clic.opt(subcommand=True)] = None

    base = PyPr22.parse_from([])
    assert isinstance(base, Run)
    assert base.warnings == ()

    help_out = PyPr22.parse_from(["--help"])
    assert isinstance(help_out, Exit)
    assert "legacy-port" not in help_out.stdout
    assert "deprecated: use --port" in help_out.stdout
    assert "deprecated: use serve" in help_out.stdout

    cfg = tmp_path / "app.toml"
    cfg.write_text(
        'old_host = "h"\nold_secret = "PY_DEP_SECRET_CANARY"\nsched = "legacy-sched"\n',
        encoding="utf-8",
    )
    dep = PyPr22.parse_from(["-c", str(cfg), "--legacy-port=4040", "old-serve"])
    assert isinstance(dep, Run)
    assert dep.value.port == 4040
    assert isinstance(dep.value.sched, LegacySched)
    assert isinstance(dep.value.cmd, OldServe)
    assert len(dep.warnings) == 5
    assert all(w.kind == "deprecated" for w in dep.warnings)
    for w in dep.warnings:
        assert "PY_DEP_SECRET_CANARY" not in str(w)
    secret_w = next(w for w in dep.warnings if w.path == ("old_secret",))
    assert secret_w.line is None

    with pytest.raises(ClicError) as bad_parse:
        PyPr22.parse_from(
            ["--range.lo=20", "--range.hi=5", "--min-w=9", "--max-w=2", "--sched={ every = 0 }"]
        )
    assert bad_parse.value.kind == "validation"
    assert "lo must be <= hi" in bad_parse.value.message
    assert "min_w must be <= max_w" in bad_parse.value.message
    assert "interval must be > 0" in bad_parse.value.message

    with pytest.raises(ClicError) as bad_root_sub:
        PyPr22.parse_from(["--port=9999", "old-serve"])
    assert bad_root_sub.value.kind == "validation"
    assert "port 9999 forbidden with old-serve" in bad_root_sub.value.message

    with pytest.raises(ClicError) as bad_sub:
        PyPr22.parse_from(["old-serve", "--workers=13"])
    assert bad_sub.value.kind == "validation"
    assert "unlucky worker count" in bad_sub.value.message

    PyPr22(port=8080, cmd=OldServe(workers=2)).validate()
    with pytest.raises(ClicError) as bad_direct:
        PyPr22(
            port=9999,
            range=RangeCfg(lo=9, hi=1),
            flat=FlatCfg(min_w=8, max_w=2),
            sched=Every(value=0),
            cmd=OldServe(workers=13),
        ).validate()
    assert bad_direct.value.kind == "validation"
    assert "port 9999 forbidden with old-serve" in bad_direct.value.message
    assert "lo must be <= hi" in bad_direct.value.message
    assert "min_w must be <= max_w" in bad_direct.value.message
    assert "interval must be > 0" in bad_direct.value.message
    assert "unlucky worker count" in bad_direct.value.message

def test_structured_prompter_yaml_render_and_custom_format_serialize(
    tmp_path: pathlib.Path,
) -> None:
    class Mode(Enum):
        FAST = "fast"
        SAFE = "safe"

    @clic.subcommand()
    @dataclass
    class Serve:
        port: int = 8080

    @clic.command(name="pypr23", interactive=True)
    @dataclass
    class PyPr23:
        cmd: Annotated[Serve, clic.opt(subcommand=True)]
        name: str = "demo"
        token: Annotated[Secret[str], clic.opt(prompt="API Token")] = field(
            default_factory=lambda: Secret("py-hidden-def")
        )
        tls: bool = True
        mode: Annotated[Mode, clic.opt(prompt=True)] = Mode.FAST

    seen: list[clic.PromptRequest] = []

    class StructuredPrompter:
        def is_interactive(self) -> bool:
            return True

        def prompt(self, request: clic.PromptRequest) -> str | None:
            seen.append(request)
            if request.path == ("token",):
                return "py-prompted-secret"
            if request.path == ("mode",):
                return "safe"
            if request.path == ():
                return "serve"
            return ""

    res = PyPr23.parse_from(
        ["--tls"],
        options=clic.ParseOptions().with_prompter(StructuredPrompter()),
    )
    assert isinstance(res, Run)
    assert res.value.token.expose() == "py-prompted-secret"
    assert res.value.mode is Mode.SAFE
    assert isinstance(res.value.cmd, Serve)
    assert len(seen) == 3
    assert seen[0].path == ("token",)
    assert seen[0].label == "API Token"
    assert seen[0].kind == "secret"
    assert seen[0].secret is True
    assert seen[0].default is None
    assert seen[1].path == ("mode",)
    assert seen[1].kind == "choice"
    assert seen[1].choices == ("fast", "safe")
    assert seen[1].default == "fast"
    assert seen[2].path == ()
    assert seen[2].kind == "choice"
    assert seen[2].choices == ("serve",)

    class KvFormat:
        def extensions(self) -> list[str]:
            return ["kv"]

        def parse(self, text: str, *, name: str = "") -> dict[str, Any]:
            out: dict[str, Any] = {}
            for line in text.splitlines():
                if "=" in line:
                    k, v = line.split("=", 1)
                    out[k.strip()] = v.strip()
            return out

        def serialize(self, data: dict[str, Any]) -> str:
            return "".join(
                f"{k}={v}\n" for k, v in data.items() if isinstance(v, (str, int, bool))
            )

    class RoFormat:
        def extensions(self) -> list[str]:
            return ["ro"]

        def parse(self, text: str, *, name: str = "") -> dict[str, Any]:
            return {}

    kv_eff = PyPr23.parse_from(
        ["--name", "yes", "--print-config", "kv", "serve"],
        env={"PYPR23_TOKEN": "PY_SER_CANARY"},
        options=clic.ParseOptions().with_format(KvFormat()),
    )
    assert isinstance(kv_eff, Exit)
    assert "name=yes\n" in kv_eff.stdout
    assert "token=<redacted>\n" in kv_eff.stdout
    assert "PY_SER_CANARY" not in kv_eff.stdout

    kv_def = PyPr23.parse_from(
        ["--print-default-config=kv"],
        options=clic.ParseOptions().with_format(KvFormat()),
    )
    assert isinstance(kv_def, Exit)
    assert "name=demo\n" in kv_def.stdout
    assert "token=<redacted>\n" in kv_def.stdout
    assert "py-hidden-def" not in kv_def.stdout

    with pytest.raises(ClicError) as ro_err:
        PyPr23.parse_from(
            ["--print-default-config=ro"],
            options=clic.ParseOptions().with_format(RoFormat()),
        )
    assert "does not support serialization" in ro_err.value.message

    yaml_eff = PyPr23.parse_from(
        ["--name", "yes", "--mode", "safe", "--print-config", "yaml", "serve", "--port", "9090"],
        env={"PYPR23_TOKEN": "PY_YAML_CANARY"},
    )
    assert isinstance(yaml_eff, Exit)
    assert 'name: "yes"' in yaml_eff.stdout
    assert 'token: "<redacted>"' in yaml_eff.stdout
    assert "PY_YAML_CANARY" not in yaml_eff.stdout
    assert "port: 9090" in yaml_eff.stdout

    cfg_yaml = tmp_path / "eff.yaml"
    cfg_yaml.write_text(
        "\n".join(
            line for line in yaml_eff.stdout.splitlines() if not line.lstrip().startswith("token:")
        )
        + "\n",
        encoding="utf-8",
    )
    rt = PyPr23.parse_from(
        ["-c", str(cfg_yaml), "serve"],
        env={"PYPR23_TOKEN": "PY_YAML_RT"},
    )
    assert isinstance(rt, Run)
    assert rt.value.name == "yes"
    assert rt.value.mode is Mode.SAFE
    assert rt.value.cmd.port == 9090

    yaml_def = PyPr23.parse_from(["--print-default-config=yml"])
    assert isinstance(yaml_def, Exit)
    assert "# Default configuration template for pypr23" in yaml_def.stdout
    assert 'token: "<redacted>"' in yaml_def.stdout
    assert "py-hidden-def" not in yaml_def.stdout

def test_subcommand_aliases_default_external_and_cli_grammar_extensions() -> None:
    @clic.subcommand(aliases=["s", "srv"], hidden_aliases=["old-s"], default=True)
    @dataclass
    class Serve:
        port: Annotated[int, clic.opt(short="p")] = 8080

    @clic.subcommand()
    @dataclass
    class RunCmd:
        files: Annotated[list[str], clic.opt(positional=True)] = field(
            default_factory=list
        )
        extra: Annotated[list[str], clic.opt(positional=True, last=True)] = field(
            default_factory=list
        )

    @clic.subcommand()
    @dataclass
    class ExecCmd:
        argv: Annotated[list[str], clic.opt(positional=True, trailing=True)] = field(
            default_factory=list
        )

    @clic.subcommand(external=True)
    @dataclass
    class External:
        args: list[str] = field(default_factory=list)

    @clic.command(name="pypr31")
    @dataclass
    class PyPr31:
        cmd: Annotated[Serve | RunCmd | ExecCmd | External, clic.opt(subcommand=True)]
        color_mode: Annotated[
            str | None, clic.opt(short="C", default_missing_value="always")
        ] = None
        headers: Annotated[dict[str, str], clic.opt(short="H")] = field(
            default_factory=dict
        )
        tags: Annotated[list[str], clic.opt(delimiter=",")] = field(
            default_factory=list
        )

    r1 = PyPr31.parse_from(
        ["--color-mode", "-H", "A=1", "-H", "B=2", "--tags", "x,y", "--tags", "z"],
        env={"PYPR31_SERVE__PORT": "7171"},
    )
    assert isinstance(r1, Run)
    assert r1.value.color_mode == "always"
    assert r1.value.headers == {"A": "1", "B": "2"}
    assert r1.value.tags == ["x", "y", "z"]
    assert isinstance(r1.value.cmd, Serve) and r1.value.cmd.port == 7171

    r2 = PyPr31.parse_from(["--color-mode=never", "old-s", "-p", "9002"])
    assert isinstance(r2, Run)
    assert r2.value.color_mode == "never"
    assert isinstance(r2.value.cmd, Serve) and r2.value.cmd.port == 9002

    r_last = PyPr31.parse_from(["run-cmd", "a.py", "b.py", "--", "--verbose", "-k"])
    assert isinstance(r_last, Run)
    assert isinstance(r_last.value.cmd, RunCmd)
    assert r_last.value.cmd.files == ["a.py", "b.py"]
    assert r_last.value.cmd.extra == ["--verbose", "-k"]

    r_trail = PyPr31.parse_from(["exec-cmd", "echo", "--help", "-H", "nope"])
    assert isinstance(r_trail, Run)
    assert isinstance(r_trail.value.cmd, ExecCmd)
    assert r_trail.value.cmd.argv == ["echo", "--help", "-H", "nope"]

    r_ext = PyPr31.parse_from(["custom-tool", "--help", "--flag=1"])
    assert isinstance(r_ext, Run)
    assert isinstance(r_ext.value.cmd, External)
    assert r_ext.value.cmd.args == ["custom-tool", "--help", "--flag=1"]

    r_env = PyPr31.parse_from(["srv"], env={"PYPR31_TAGS": "e1,e2"})
    assert isinstance(r_env, Run)
    assert r_env.value.tags == ["e1", "e2"]

    h = PyPr31.parse_from(["--help"])
    assert isinstance(h, Exit)
    assert "[default; aliases: s, srv]" in h.stdout
    assert "--color-mode[=<string>]" in h.stdout
    assert "old-s" not in h.stdout
    assert "external" not in h.stdout

def test_config_layers_stdin_discovery_and_env_fallbacks(
    tmp_path: pathlib.Path,
) -> None:
    outer = tmp_path / "outer"
    repo = outer / "repo"
    sub = repo / "sub"
    sub.mkdir(parents=True)
    (repo / ".git").mkdir()
    (outer / ".pypr32rc.toml").write_text('host = "outer-ignored"\n')
    (repo / ".pypr32rc.toml").write_text('host = "repo-host"\nport = 7001\n')
    extless = sub / ".myrc"
    extless.write_text('{"layer": "extless-json"}')

    @clic.command(
        name="pypr32",
        discover=clic.Discover(walk_up=True, local=True, stop_at=(".git",)),
        config_name=(".pypr32rc", "pypr32"),
    )
    @dataclass
    class PyPr32:
        host: str = "def-host"
        port: int = 8080
        layer: str = "def-layer"
        token: Annotated[
            str, clic.opt(env=("PY_NEW_TOK", "PY_OLD_TOK", "PYPR32_LEGACY_TOK"))
        ] = "none"

    opts = (
        clic.ParseOptions()
        .with_cwd(sub)
        .with_default_format("json")
        .with_base_config_str("toml", 'host = "base-preset"\n')
        .with_optional_config_file(sub / "absent.toml")
        .with_config_str("json", '{"port": 7002}')
        .with_stdin('{"port": 7777}')
    )
    res = PyPr32.parse_from(
        ["-c", str(extless), "-c", "-"],
        env={"PY_OLD_TOK": "from-fallback", "PYPR32_LEGACY_TOK": "lower"},
        options=opts,
    )
    assert isinstance(res, Run)
    assert res.value.host == "repo-host"
    assert res.value.port == 7777
    assert res.value.layer == "extless-json"
    assert res.value.token == "from-fallback"
    assert res.warnings == ()

    res2 = PyPr32.parse_from(
        [],
        env={"PY_NEW_TOK": "primary", "PY_OLD_TOK": "fallback"},
        options=clic.ParseOptions().with_cwd(sub),
    )
    assert isinstance(res2, Run)
    assert res2.value.token == "primary"

    res3 = PyPr32.parse_from(
        ["-c", "toml:-"],
        options=clic.ParseOptions()
        .with_cwd(sub)
        .with_default_format("json")
        .with_stdin("port = 9191\n"),
    )
    assert isinstance(res3, Run)
    assert res3.value.port == 9191

def test_constraints_len_gt_lt_unique_and_dotted_defaulted_relations() -> None:
    @dataclass
    class Tls:
        cert: str | None = None
        key: str | None = None

    @clic.command(name="pypr33")
    @dataclass
    class PyPr33:
        workers: Annotated[int, clic.opt(gt=0, lt=64)] = 4
        ratio: Annotated[float, clic.opt(gt=0.0, lt=1.0)] = 0.5
        big: Annotated[
            int,
            clic.opt(
                bits="u128",
                min=200_000_000_000_000_000_000_000_000_000_000_000_000,
                max=300_000_000_000_000_000_000_000_000_000_000_000_000,
            ),
        ] = 250_000_000_000_000_000_000_000_000_000_000_000_000
        label: Annotated[str, clic.opt(min_len=2, max_len=4)] = "ok"
        tags: Annotated[list[str], clic.opt(min_len=1, max_len=3, unique=True)] = field(
            default_factory=lambda: ["a"]
        )
        port: Annotated[int, clic.opt(requires="tls.key")] = 8080
        unix_socket: Annotated[
            str | None, clic.opt(conflicts_with=("port", "tls.cert"))
        ] = None
        tls: Tls = field(default_factory=Tls)

    r_ok = PyPr33.parse_from(["--unix-socket", "/tmp/s", "--label", "éé"])
    assert isinstance(r_ok, Run)
    assert r_ok.value.label == "éé"
    r_ok.value.validate()

    with pytest.raises(ClicError) as exc:
        PyPr33.parse_from(
            [
                "--workers",
                "0",
                "--ratio",
                "1.0",
                "--label",
                "é",
                "--tags",
                "x",
                "--tags",
                "x",
                "--port",
                "9090",
                "--unix-socket",
                "/tmp/s",
                "--tls.cert",
                "c.pem",
            ]
        )
    msg = exc.value.message
    assert "greater than 0" in msg
    assert "less than 1" in msg
    assert "length 1 must be at least 2" in msg
    assert "duplicate item in list" in msg
    assert "requires `tls.key`" in msg
    assert "cannot be used together with `port`" in msg
    assert "cannot be used together with `tls.cert`" in msg

    with pytest.raises(ClicError) as val_exc:
        PyPr33(tags=["dup", "dup"], unix_socket="/tmp/s", tls=Tls(cert="c.pem")).validate()
    assert "duplicate item in list" in val_exc.value.message
    assert "cannot be used together with `tls.cert`" in val_exc.value.message
    assert "cannot be used together with `port`" not in val_exc.value.message

    h = PyPr33.parse_from(["--help"])
    assert isinstance(h, Exit)
    assert "requires: --tls.key" in h.stdout
    assert "conflicts with: --port, --tls.cert" in h.stdout
    assert "unique" in h.stdout

def test_help_formatting_diff_config_scoped_default_schema_and_completions() -> None:
    import json

    @clic.subcommand(hidden=True)
    @dataclass
    class Internal:
        flag: bool = False

    @clic.subcommand(before_help="Serve banner.", after_help="Serve footer.")
    @dataclass
    class ServeReq:
        """Start the server.

        Runs until interrupted.
        """

        target: Annotated[
            str,
            clic.opt(positional=True, cli_only=True, value_name="TARGET", value_hint="path"),
        ]
        port: Annotated[int, clic.opt(short="p", value_name="PORT")] = 8080

    @clic.command(
        name="pypr41",
        version="1.0.0",
        before_help="Before py.",
        after_help="After py.",
    )
    @dataclass
    class PyPr41App:
        """Root summary.

        Detailed root paragraph.
        """

        cmd: Annotated[ServeReq | Internal, clic.opt(subcommand=True)]
        host: Annotated[
            str,
            clic.opt(
                doc="Bind host\n\nSecond host line.",
                help_heading="Network",
                value_name="HOST",
                value_hint="hostname",
            ),
        ] = "localhost"
        secret: Secret[str] = field(default_factory=lambda: Secret("PY_SCHEMA_SECRET"))

    h_short = PyPr41App.parse_from(["-h"])
    assert isinstance(h_short, Exit)
    assert "Before py." in h_short.stdout
    assert "Network:" in h_short.stdout
    assert "--host <HOST>" in h_short.stdout
    assert "Detailed root paragraph." not in h_short.stdout
    assert "internal" not in h_short.stdout

    h_verb = PyPr41App.parse_from(["help", "serve-req"])
    assert isinstance(h_verb, Exit)
    assert "Serve banner." in h_verb.stdout
    assert "Runs until interrupted." in h_verb.stdout
    assert "<TARGET>" in h_verb.stdout
    assert "Serve footer." in h_verb.stdout

    pc = PyPr41App.parse_from(["--print-config", "serve-req", "--port", "9090"])
    assert isinstance(pc, Exit)
    assert "port = 9090" in pc.stdout
    assert "PY_SCHEMA_SECRET" not in pc.stdout

    diff = PyPr41App.parse_from(["--print-config-diff=json", "serve-req", "--port", "9090"])
    assert isinstance(diff, Exit)
    parsed_diff = json.loads(diff.stdout)
    assert parsed_diff == {"serve_req": {"port": 9090}}

    sub_def = PyPr41App.parse_from(["serve-req", "--print-default-config=json"])
    assert isinstance(sub_def, Exit)
    assert json.loads(sub_def.stdout) == {"serve_req": {"port": 8080}}

    sch = PyPr41App.parse_from(["--print-schema"])
    assert isinstance(sch, Exit)
    doc = json.loads(sch.stdout)
    assert doc["$schema"] == "https://json-schema.org/draft/2020-12/schema"
    assert doc["properties"]["secret"]["writeOnly"] is True
    assert "default" not in doc["properties"]["secret"]
    assert "internal" not in doc["properties"]
    assert "PY_SCHEMA_SECRET" not in sch.stdout

    zsh = PyPr41App.parse_from(["--completions", "zsh"])
    assert isinstance(zsh, Exit)
    assert "COMPREPLY" not in zsh.stdout
    assert "_hosts" in zsh.stdout
    assert "internal" not in zsh.stdout

def test_secret_file_and_interactive_prompting_completeness(
    tmp_path: pathlib.Path,
) -> None:
    @dataclass
    class AuthNone:
        pass

    @dataclass
    class AuthBasic:
        user: str
        passwd: Annotated[Secret[str], clic.opt(prompt="Basic Pass", prompt_confirm=True)]

    @clic.command(name="pypr42", interactive=True)
    @dataclass
    class PyPr42App:
        token: Annotated[
            Secret[str],
            clic.opt(secret_file=True, prompt="API Token", prompt_confirm=True),
        ]
        auth: AuthNone | AuthBasic
        endpoint: tuple[str, int]
        port: Annotated[int, clic.opt(prompt=True)] = 8080

    tok_file = tmp_path / "tok.txt"
    tok_file.write_text("file-tok-value\r\n", encoding="utf-8")

    cli_res = PyPr42App.parse_from(
        ["--token-file", str(tok_file), "--auth", "auth-none", "--endpoint", '["h", 80]'],
    )
    assert isinstance(cli_res, Run)
    assert cli_res.value.token.expose() == "file-tok-value"
    assert cli_res.value.endpoint == ("h", 80)

    env_res = PyPr42App.parse_from(
        ["--auth", "auth-none", "--endpoint", '["h", 80]'],
        env={"PYPR42_TOKEN_FILE": str(tok_file)},
    )
    assert isinstance(env_res, Run)
    assert env_res.value.token.expose() == "file-tok-value"

    with pytest.raises(ClicError) as conflict_exc:
        PyPr42App.parse_from(
            ["--auth", "auth-none", "--endpoint", '["h", 80]'],
            env={"PYPR42_TOKEN": "direct", "PYPR42_TOKEN_FILE": str(tok_file)},
        )
    assert conflict_exc.value.kind == "usage"

    # 2. Interactive prompting: confirm mismatch + retry, payload enum struct variant,
    prompted = PyPr42App.parse_from(
        [],
        options=ParseOptions().with_mock_prompts(
            [
                "pw1",
                "pw2",  # mismatch
                "tok-ok",
                "tok-ok",
                "auth-basic",
                "alice",
                "sub-pw",
                "sub-pw",
                "svc.local",
                "9000",
                "",  # keep default port 8080
            ]
        ),
    )
    assert isinstance(prompted, Run)
    assert prompted.value.token.expose() == "tok-ok"
    assert isinstance(prompted.value.auth, AuthBasic)
    assert prompted.value.auth.user == "alice"
    assert prompted.value.auth.passwd.expose() == "sub-pw"
    assert prompted.value.endpoint == ("svc.local", 9000)
    assert prompted.value.port == 8080

    cfg_text = 'token = "<redacted>"\nauth = "auth-none"\nendpoint = ["h", 443]\nport = 8081\n'
    reprompted = PyPr42App.parse_from(
        [],
        options=ParseOptions()
        .with_config_str("toml", cfg_text)
        .with_mock_prompts(["reloaded-tok", "reloaded-tok"]),
    )
    assert isinstance(reprompted, Run)
    assert reprompted.value.token.expose() == "reloaded-tok"
    assert reprompted.value.port == 8081

    h = PyPr42App.parse_from(["--help"])
    assert isinstance(h, Exit)
    assert "--token-file <file>" in h.stdout
    assert "PYPR42_TOKEN_FILE" in h.stdout

def test_typing_surface_error_kind_path_contract_and_help_width(
    tmp_path: pathlib.Path,
) -> None:
    import datetime

    pkg_dir = pathlib.Path(clic.__file__).resolve().parent
    assert (pkg_dir / "py.typed").is_file()

    cp = Path("a/b")
    pp = pathlib.Path("a/b")
    assert cp == pp
    assert pp == cp
    assert hash(cp) == hash(pp)
    assert len({cp, pp}) == 1
    assert {cp: "ok"}[pp] == "ok"
    assert cp != "a/b"
    assert "a/b" != cp

    @clic.command(name="pypr43a")
    @dataclass
    class App(clic.ClicCommand):
        resolved: Annotated[
            Path,
            clic.opt(
                doc="Resolved config-relative path with a long help line to check terminal wrapping"
            ),
        ]
        literal: Annotated[
            pathlib.Path,
            clic.opt(
                doc="Literal non-resolved filesystem path preserved exactly as provided by the caller"
            ),
        ]
        legacy: Annotated[str, clic.opt(deprecated="use --resolved")] = "old"
        when: datetime.date = datetime.date(2026, 1, 2)

    nested = tmp_path / "nested"
    nested.mkdir()
    cfg = nested / "app.toml"
    cfg.write_text(
        'resolved = "data/in.txt"\nliteral = "data/in.txt"\nlegacy = "v"\n',
        encoding="utf-8",
    )

    res = clic.parse_from(App, ["--config", str(cfg)])
    assert isinstance(res, Run)
    assert isinstance(res.value.resolved, Path)
    assert isinstance(res.value.literal, pathlib.Path)
    assert not isinstance(res.value.literal, Path)
    assert res.value.resolved == nested / "data" / "in.txt"
    assert res.value.literal == pathlib.Path("data/in.txt")
    assert len(res.warnings) == 1
    assert res.warnings[0].kind is clic.WarningKind.DEPRECATED
    assert res.warnings[0].kind == "deprecated"

    with pytest.raises(ClicError) as usage_exc:
        clic.parse_from(App, ["--unknown-flag"])
    assert usage_exc.value.kind is clic.ErrorKind.USAGE
    assert usage_exc.value.kind == "usage"
    assert usage_exc.value.issues[0].kind is clic.ErrorKind.USAGE

    narrow = App.parse_from(["--help"], options=ParseOptions().with_help_width(45))
    wide = App.parse_from(["--help"], options=ParseOptions().with_help_width(140))
    assert isinstance(narrow, Exit) and isinstance(wide, Exit)
    assert "--literal <path>" in narrow.stdout
    assert len(narrow.stdout.splitlines()) > len(wide.stdout.splitlines())

    with pytest.raises(ValueError):
        ParseOptions().with_help_width(-1)
    with pytest.raises(ValueError):
        ParseOptions().with_help_width(True)  # type: ignore[arg-type]

def test_literal_sets_variadic_tuples_aliases_and_stdlib_types() -> None:
    import datetime
    from decimal import Decimal
    import ipaddress
    from typing import Literal
    import uuid

    custom_uuid_calls: list[str] = []

    def parse_prefixed_uuid(raw: str) -> uuid.UUID:
        custom_uuid_calls.append(raw)
        return uuid.UUID(raw.removeprefix("id:"))

    @clic.command(name="pypr43b")
    @dataclass
    class StdApp(clic.ClicCommand):
        mode: Literal["fast", "safe"] = "fast"
        opt_lit: Literal["a", "b"] | None = None
        tags: Annotated[set[str], clic.opt(delimiter=",", unique=True)] = field(
            default_factory=lambda: {"alpha", "beta"}
        )
        pins: Annotated[frozenset[int], clic.opt(delimiter=",")] = field(
            default_factory=lambda: frozenset({1, 2})
        )
        ports: Annotated[tuple[int, ...], clic.opt(delimiter=",")] = (80, 443)
        req_id: uuid.UUID = uuid.UUID("12345678-1234-5678-1234-567812345678")
        custom_id: Annotated[uuid.UUID, clic.opt(parse=parse_prefixed_uuid)] = (
            uuid.UUID("00000000-0000-0000-0000-000000000001")
        )
        price: Decimal = Decimal("12.50")
        v4: ipaddress.IPv4Address = ipaddress.IPv4Address("127.0.0.1")
        v6: ipaddress.IPv6Address = ipaddress.IPv6Address("::1")
        net4: ipaddress.IPv4Network = ipaddress.IPv4Network("10.0.0.0/8")
        net6: ipaddress.IPv6Network = ipaddress.IPv6Network("fd00::/8")
        if4: ipaddress.IPv4Interface = ipaddress.IPv4Interface("10.0.0.1/24")
        if6: ipaddress.IPv6Interface = ipaddress.IPv6Interface("fd00::1/64")
        day: datetime.date = datetime.date(2026, 5, 1)
        at: datetime.time = datetime.time(9, 30, 0)
        stamp: datetime.datetime = datetime.datetime(2026, 5, 1, 9, 30, 0)
        timeout: datetime.timedelta = datetime.timedelta(seconds=30)
        windows: dict[str, datetime.timedelta] = field(
            default_factory=lambda: {"read": datetime.timedelta(seconds=5)}
        )
        secret_id: Secret[uuid.UUID] | None = None

    help_out = StdApp.parse_from(["--help"])
    assert isinstance(help_out, Exit)
    assert "fast" in help_out.stdout and "safe" in help_out.stdout
    assert "30s" in help_out.stdout
    assert "{read=5s}" in help_out.stdout

    def_res = StdApp.parse_from([])
    assert isinstance(def_res, Run)
    cfg = def_res.value
    assert cfg.mode == "fast"
    assert cfg.tags == {"alpha", "beta"}
    assert cfg.pins == frozenset({1, 2})
    assert cfg.ports == (80, 443)
    assert cfg.timeout == datetime.timedelta(seconds=30)
    cfg.validate()

    parsed = StdApp.parse_from(
        [
            "--mode",
            "safe",
            "--opt-lit",
            "b",
            "--tags",
            "x,y",
            "--pins",
            "10,20,10",
            "--ports",
            "8080,8443,9000",
            "--req-id",
            "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee",
            "--custom-id",
            "id:11111111-2222-3333-4444-555555555555",
            "--price",
            "99.95",
            "--v4",
            "192.168.1.10",
            "--v6",
            "2001:db8::1",
            "--net4",
            "192.168.0.0/16",
            "--net6",
            "2001:db8::/32",
            "--if4",
            "192.168.1.10/24",
            "--if6",
            "2001:db8::1/64",
            "--day",
            "2026-12-31",
            "--at",
            "23:59:59",
            "--stamp",
            "2026-12-31T23:59:59",
            "--timeout",
            "1h30m500ms",
            "--windows.write",
            "2d",
            "--windows.idle",
            "15",
        ],
        env={"PYPR43B_SECRET_ID": "ffffffff-0000-1111-2222-333333333333"},
    )
    assert isinstance(parsed, Run)
    v = parsed.value
    assert v.mode == "safe"
    assert v.opt_lit == "b"
    assert v.tags == {"x", "y"}
    assert v.pins == frozenset({10, 20})
    assert v.ports == (8080, 8443, 9000)
    assert v.req_id == uuid.UUID("aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee")
    assert v.custom_id == uuid.UUID("11111111-2222-3333-4444-555555555555")
    assert custom_uuid_calls == ["id:11111111-2222-3333-4444-555555555555"]
    assert v.price == Decimal("99.95")
    assert v.v4 == ipaddress.IPv4Address("192.168.1.10")
    assert v.v6 == ipaddress.IPv6Address("2001:db8::1")
    assert v.net4 == ipaddress.IPv4Network("192.168.0.0/16")
    assert v.net6 == ipaddress.IPv6Network("2001:db8::/32")
    assert v.if4 == ipaddress.IPv4Interface("192.168.1.10/24")
    assert v.if6 == ipaddress.IPv6Interface("2001:db8::1/64")
    assert v.day == datetime.date(2026, 12, 31)
    assert v.at == datetime.time(23, 59, 59)
    assert v.stamp == datetime.datetime(2026, 12, 31, 23, 59, 59)
    assert v.timeout == datetime.timedelta(hours=1, minutes=30, milliseconds=500)
    assert v.windows["write"] == datetime.timedelta(days=2)
    assert v.windows["idle"] == datetime.timedelta(seconds=15)
    assert v.secret_id is not None
    assert v.secret_id.expose() == uuid.UUID("ffffffff-0000-1111-2222-333333333333")
    v.validate()

    with pytest.raises(ClicError) as lit_err:
        StdApp.parse_from(["--mode", "turbo"])
    assert lit_err.value.kind is clic.ErrorKind.DESERIALIZE

    with pytest.raises(ClicError) as dup_err:
        StdApp.parse_from(["--tags", "a,a"])
    assert dup_err.value.kind is clic.ErrorKind.VALIDATION

    for bad_dur in ("", "abc", "nan", "9999999999999999d"):
        with pytest.raises(ClicError) as dur_err:
            StdApp.parse_from(["--timeout", bad_dur])
        assert dur_err.value.kind is clic.ErrorKind.DESERIALIZE

    bad_lit_inst = StdApp(mode="bogus")  # type: ignore[arg-type]
    with pytest.raises(ClicError) as val_lit_err:
        bad_lit_inst.validate()
    assert val_lit_err.value.kind is clic.ErrorKind.DESERIALIZE

    bad_date_inst = StdApp(day=datetime.datetime(2026, 1, 1, 0, 0))
    with pytest.raises(TypeError):
        bad_date_inst.validate()

    # PEP 695 `type Alias = ...` support on Python 3.12+ (exec'd so 3.11 parses this file).
    if sys.version_info >= (3, 12):
        ns: dict[str, Any] = {
            "clic": clic,
            "dataclass": dataclass,
            "Annotated": Annotated,
            "field": field,
        }
        exec(
            """
type Port = Annotated[int, clic.opt(bits="u16", min=1, max=65535)]
type Key = str

@clic.command(name="pep695")
@dataclass
class AliasApp:
    port: Annotated[Port, clic.opt(doc="Listening port")] = 8080
    extra: list[Port] = field(default_factory=list)
    named: dict[Key, Port] = field(default_factory=dict)
""",
            ns,
        )
        AliasApp = ns["AliasApp"]
        ok = AliasApp.parse_from(["--port", "9090", "--extra", "80", "--named.a", "443"])
        assert isinstance(ok, Run)
        assert ok.value.port == 9090
        assert ok.value.extra == [80]
        assert ok.value.named == {"a": 443}
        with pytest.raises(ClicError) as p_err:
            AliasApp.parse_from(["--port", "0"])
        assert p_err.value.kind is clic.ErrorKind.VALIDATION

def test_forward_refs_init_false_newtype_constraints_and_strict_validate() -> None:
    @dataclass
    class BaseNet:
        host: str = "localhost"

    @clic.variant(newtype=True)
    @dataclass
    class PortTarget:
        port: Annotated[
            int,
            clic.opt(
                bits="u16",
                min=1,
                max=65535,
                validate=lambda p: None if p != 13 else "port 13 is unlucky",
            ),
        ]
        summary: str = field(init=False)

        def __post_init__(self) -> None:
            self.summary = f"tcp:{self.port}"

    @clic.variant()
    @dataclass
    class Disabled:
        pass

    @clic.subcommand(name="serve")
    @dataclass
    class ServeSub(BaseNet):
        port: Annotated[int, clic.opt(bits="u16", min=1)] = 8080
        endpoint: str = field(init=False)

        def __post_init__(self) -> None:
            self.endpoint = f"{self.host}:{self.port}"

    @dataclass
    class UnknownSub:
        x: int = 1

    @clic.command(name="pypr43c")
    @dataclass
    class FullApp(clic.ClicCommand):
        target: PortTarget | Disabled = field(default_factory=Disabled)
        ratio: Annotated[float, clic.opt(bits="f32", min=0.0)] = 1.0
        cmd: Annotated[ServeSub, clic.opt(subcommand=True)] = field(
            default_factory=lambda: ServeSub()
        )
        computed: str = field(init=False)

        def __post_init__(self) -> None:
            ep = getattr(self.cmd, "endpoint", "none")
            self.computed = f"{ep}|{self.ratio}"

    help_res = FullApp.parse_from(["--help"])
    assert isinstance(help_res, Exit)
    assert "--computed" not in help_res.stdout

    ok = FullApp.parse_from(
        ["--target.port-target", "8443", "serve", "--host", "api", "--port", "9000"]
    )
    assert isinstance(ok, Run)
    assert isinstance(ok.value.target, PortTarget)
    assert ok.value.target.summary == "tcp:8443"
    assert ok.value.cmd.endpoint == "api:9000"
    assert ok.value.computed == "api:9000|1.0"
    ok.value.validate()

    with pytest.raises(ClicError) as nt_min:
        FullApp.parse_from(["--target.port-target", "0", "serve"])
    assert nt_min.value.kind is clic.ErrorKind.VALIDATION

    with pytest.raises(ClicError) as nt_val:
        FullApp.parse_from(["--target.port-target", "13", "serve"])
    assert "unlucky" in str(nt_val.value)

    with pytest.raises(ClicError) as nt_direct_min:
        FullApp(target=PortTarget(port=0), cmd=ServeSub()).validate()
    assert nt_direct_min.value.kind is clic.ErrorKind.VALIDATION

    with pytest.raises(ClicError) as nt_direct_val:
        FullApp(target=PortTarget(port=13), cmd=ServeSub()).validate()
    assert "unlucky" in str(nt_direct_val.value)

    with pytest.raises(ClicError) as u16_over:
        FullApp(cmd=ServeSub(port=70000)).validate()
    assert "u16" in str(u16_over.value)

    with pytest.raises(ClicError) as f32_over:
        FullApp(ratio=1e40, cmd=ServeSub()).validate()
    assert "f32" in str(f32_over.value)

    with pytest.raises(ClicError) as nan_err:
        FullApp(ratio=float("nan"), cmd=ServeSub()).validate()
    assert nan_err.value.kind is clic.ErrorKind.VALIDATION

    with pytest.raises(ClicError) as missing_sub:
        FullApp(cmd=None).validate()  # type: ignore[arg-type]
    assert "missing required subcommand" in str(missing_sub.value)

    with pytest.raises(ClicError) as bogus_sub:
        FullApp(cmd=UnknownSub()).validate()  # type: ignore[arg-type]
    assert bogus_sub.value.kind is clic.ErrorKind.VALIDATION
    assert "UnknownSub" in str(bogus_sub.value)

    @clic.command(name="pypr43reqsub")
    @dataclass
    class ReqSubApp:
        cmd: Annotated[ServeSub, clic.opt(subcommand=True)]

    with pytest.raises(ClicError) as req_missing_sub:
        ReqSubApp(cmd=None).validate()  # type: ignore[arg-type]
    assert req_missing_sub.value.kind is clic.ErrorKind.VALIDATION
    assert "missing required subcommand" in str(req_missing_sub.value)


def test_grammar_extensions_aliases_negate_local_num_args_punct_and_dotted() -> None:
    @clic.subcommand(name="commit")
    @dataclass
    class CommitSub:
        reedit: Annotated[str | None, clic.opt(short="C")] = None

    @clic.command(name="pygram", no_config=True)
    @dataclass
    class PyGram:
        dir: Annotated[str | None, clic.opt(short="C", local=True)] = None
        pager: Annotated[
            bool,
            clic.opt(short="p", negate_short="P", negate_long="no-pager"),
        ] = True
        extract: Annotated[
            bool,
            clic.opt(
                short="x",
                short_aliases=("e",),
                aliases=("get",),
                hidden_aliases=("legacy-get",),
            ),
        ] = False
        progress: Annotated[bool, clic.opt(short="#", long="progress-bar")] = False
        http10: Annotated[bool, clic.opt(long="http1.0")] = False
        vars: Annotated[dict[str, str], clic.opt(long="arg", num_args=2)] = field(
            default_factory=dict
        )
        pairs: Annotated[list[tuple[str, str]], clic.opt(long="pair", num_args=2)] = (
            field(default_factory=list)
        )
        cmd: Annotated[CommitSub | None, clic.opt(subcommand=True)] = None

    ok = PyGram.parse_from(
        [
            "-C",
            "/repo",
            "-P",
            "--get",
            "-#",
            "--http1.0",
            "--arg",
            "env",
            "prod",
            "--pair",
            "a",
            "b",
            "commit",
            "-C",
            "HEAD",
        ]
    )
    assert isinstance(ok, Run)
    assert ok.value.dir == "/repo"
    assert ok.value.pager is False
    assert ok.value.extract is True
    assert ok.value.progress is True
    assert ok.value.http10 is True
    assert ok.value.vars == {"env": "prod"}
    assert ok.value.pairs == [("a", "b")]
    assert ok.value.cmd == CommitSub(reedit="HEAD")

    help_res = PyGram.parse_from(["--help"])
    assert isinstance(help_res, Exit)
    assert "-P, --no-pager" in help_res.stdout
    assert "aliases: -e, --get" in help_res.stdout
    assert "legacy-get" not in help_res.stdout

    sub_help = PyGram.parse_from(["commit", "--help"])
    assert isinstance(sub_help, Exit)
    assert "--dir" not in sub_help.stdout


def test_large_schema_and_multithreaded_parsing() -> None:
    import concurrent.futures
    import dataclasses
    import shutil
    import subprocess

    # 1. 260-flag flat schema across the Python -> FFI bridge.
    flat_fields: list[tuple[Any, ...]] = [
        (f"flag_{i}", bool, False) for i in range(255)
    ]
    flat_fields.extend(
        [
            (
                "pager",
                Annotated[
                    bool,
                    clic.opt(short="p", negate_short="P", negate_long="no-pager"),
                ],
                True,
            ),
            (
                "extract",
                Annotated[
                    bool,
                    clic.opt(
                        short="x",
                        short_aliases=("e",),
                        aliases=("get",),
                        hidden_aliases=("legacy-get",),
                    ),
                ],
                False,
            ),
            ("progress", Annotated[bool, clic.opt(short="#")], False),
            ("http10", Annotated[bool, clic.opt(long="http1.0")], False),
            (
                "vars",
                Annotated[dict[str, str], clic.opt(long="arg", num_args=2)],
                field(default_factory=dict),
            ),
        ]
    )
    LargeFlat = clic.command(name="pylargeflat", version="1.0.0", no_config=True)(
        dataclasses.make_dataclass("LargeFlat", flat_fields)
    )

    flat_res = LargeFlat.parse_from(
        ["--flag-0", "--flag-254", "-P", "--get", "-#", "--http1.0", "--arg", "k", "v"]
    )
    assert isinstance(flat_res, Run)
    assert flat_res.value.flag_0 is True
    assert flat_res.value.flag_254 is True
    assert flat_res.value.pager is False
    assert flat_res.value.extract is True
    assert flat_res.value.progress is True
    assert flat_res.value.http10 is True
    assert flat_res.value.vars == {"k": "v"}

    for shell in ("bash", "zsh"):
        comp = LargeFlat.parse_from(["--completions", shell])
        assert isinstance(comp, Exit) and comp.code == 0
        assert "legacy-get" not in comp.stdout
        if shutil.which(shell):
            proc = subprocess.run(
                [shell, "-n"],
                input=comp.stdout,
                text=True,
                capture_output=True,
                check=False,
            )
            assert proc.returncode == 0, f"{shell} -n failed: {proc.stderr}"

    # 2. 50-subcommand schema with a `local` parent short flag reused by every child.
    sub_classes = []
    for i in range(50):
        sub_cls = clic.subcommand(name=f"cmd-{i}")(
            dataclasses.make_dataclass(
                f"Sub{i}",
                [("child_dir", Annotated[str | None, clic.opt(short="C")], None)],
            )
        )
        sub_classes.append(sub_cls)
    sub_union: Any = sub_classes[0]
    for cls in sub_classes[1:]:
        sub_union = sub_union | cls

    LargeSubs = clic.command(name="pylargesubs", version="1.0.0", no_config=True)(
        dataclasses.make_dataclass(
            "LargeSubs",
            [
                ("cmd", Annotated[sub_union, clic.opt(subcommand=True)]),
                (
                    "root_dir",
                    Annotated[str | None, clic.opt(short="C", local=True)],
                    None,
                ),
            ],
        )
    )
    sub_res = LargeSubs.parse_from(["-C", "/root", "cmd-49", "-C", "/child"])
    assert isinstance(sub_res, Run)
    assert sub_res.value.root_dir == "/root"
    assert isinstance(sub_res.value.cmd, sub_classes[49])
    assert sub_res.value.cmd.child_dir == "/child"

    # 3. Multi-threaded concurrent parsing & validation against one compiled command.
    def check_tag(val: str) -> None:
        if val == "bad":
            raise ValueError("tag cannot be bad")

    @clic.command(name="pymt", no_config=True)
    @dataclass
    class PyMt:
        tag: Annotated[str, clic.opt(validate=check_tag)] = "ok"
        token: Annotated[Secret[str] | None, clic.opt(env="PYMT_TOKEN")] = None
        count: int = 0

    def worker(tid: int) -> None:
        canary = f"PY_THREAD_SECRET_{tid}"
        for it in range(100):
            if it % 7 == 0:
                with pytest.raises(ClicError) as exc:
                    PyMt.parse_from(
                        ["--tag", "bad", "--count", str(it)],
                        env={"PYMT_TOKEN": canary},
                    )
                assert canary not in str(exc.value)
            else:
                tag_val = f"t{tid}-{it}"
                out = PyMt.parse_from(
                    ["--tag", tag_val, "--count", str(tid * 100 + it)],
                    env={"PYMT_TOKEN": canary},
                )
                assert isinstance(out, Run)
                assert out.value.tag == tag_val
                assert out.value.count == tid * 100 + it
                assert out.value.token is not None
                assert out.value.token.expose() == canary
                assert canary not in repr(out.value)
                out.value.validate()

    with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
        futs = [pool.submit(worker, tid) for tid in range(8)]
        for fut in futs:
            fut.result()

    # 4. Non-JSON-serializable or NaN callback responses turn into clean ClicErrors.
    class BadFormat(clic.ConfigFormat):
        def extensions(self) -> tuple[str, ...]:
            return ("badfmt",)

        def parse(self, text: str, *, name: str) -> dict[str, Any]:
            return {"ratio": float("nan")}

    @clic.command(name="pybadcb")
    @dataclass
    class PyBadCb:
        ratio: float = 1.0

    with pytest.raises(ClicError) as bad_cb_err:
        PyBadCb.parse_from(
            ["--config", "badfmt:-"],
            options=clic.ParseOptions(formats=[BadFormat()], stdin="x"),
        )
    assert bad_cb_err.value.kind is clic.ErrorKind.SYNTAX
    assert "NaN" in str(bad_cb_err.value) or "JSON" in str(bad_cb_err.value)
