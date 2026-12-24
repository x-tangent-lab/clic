"""End-to-end tests for Mojo `clic` bindings backed by `libclic_ffi`."""

from std.collections import Dict, List, Optional, Set
from std.memory import ArcPointer, Pointer
from std.os import makedirs
from std.pathlib import Path as OsPath
from std.subprocess import run as sh_run
from std.tempfile import gettempdir
from std.testing import assert_equal, assert_false, assert_true

import clic
from clic import (
    EXIT_OK,
    EXIT_USAGE,
    ClicCommand,
    ClicSubcommand,
    ClicVariant,
    Color,
    Command,
    Discover,
    Flatten,
    Format,
    FormatSpec,
    LogLevel,
    Map,
    Maybe,
    Meta,
    MetaFlag,
    Opt,
    ParseOptions,
    Path,
    PrompterSpec,
    Remap,
    Secret,
    Seq,
    Subcommand,
    SubcommandInfo,
    Tup,
    ValueEnum,
    VariantInfo,
    Verbosity,
    Written,
    exit_exited,
    exit_signaled,
    ordered,
)
from clic.json import json_quote


def _make_temp_dir(tag: String) raises -> OsPath:
    var base = gettempdir()
    var root = base.value() if base else String("/tmp")
    var d = OsPath(root) / ("clic-mojo-test-" + tag)
    makedirs(d, exist_ok=True)
    return d


def _cleanup(path: OsPath):
    try:
        _ = sh_run("rm -rf '" + String(path) + "'")
    except:
        pass


# ---------------------------------------------------------------------------
# 1. Full pipeline: layers, packs, secrets, paths, maps, subcommands, meta
# ---------------------------------------------------------------------------


@fieldwise_init
struct Route(Copyable, Defaultable, Deinitable):
    var target: Opt[String, non_empty=True]
    var tls: Bool


@fieldwise_init
struct Serve(ClicSubcommand, Copyable, Defaultable, Deinitable):
    var port: Opt[UInt16, short="p", min=1, max=65535, default=UInt16(8080)]
    var mode: Opt[String, choices="fast,safe", default="fast"]
    var routes: Opt[Map[Route], default_empty=True]
    var order: Optional[List[String]]
    var root: Optional[Path]

    @staticmethod
    def clic_subcommand() -> SubcommandInfo:
        return SubcommandInfo(about="Run the server.")


@fieldwise_init
struct Status(ClicSubcommand, Copyable, Defaultable, Deinitable):
    @staticmethod
    def clic_subcommand() -> SubcommandInfo:
        return SubcommandInfo(about="Check service status.")


@fieldwise_init
struct ServiceCli(ClicCommand, Copyable, Defaultable, Deinitable):
    var verbosity: Verbosity
    var color: Color
    var fmt: Format
    var token: Opt[Secret[String], env="API_TOKEN", doc="API access token"]
    var unset: Optional[String]
    var cmd: Subcommand[Serve, Status]

    @staticmethod
    def clic_command() -> Command:
        return Command(
            name="svc",
            version="1.0.0",
            about="Example service CLI.",
            discover=Discover(local=True),
            meta=Meta(
                prefix="clic",
                unset="clear",
                no_interactive=MetaFlag.disabled(),
            ),
        )


def test_full_pipeline_layers_packs_secrets_paths_and_meta_actions() raises:
    var tmp = _make_temp_dir("full")
    try:
        var sub_dir = tmp / "cfg"
        makedirs(sub_dir, exist_ok=True)
        (tmp / "svc.toml").write_text(
            '[serve]\nport = 7000\norder = ["api", "web"]\n'
            '[serve.routes.web]\ntarget = "127.0.0.1:80"\n'
            '[serve.routes.old]\ntarget = "127.0.0.1:1"\n'
        )
        (sub_dir / "override.json").write_text(
            '{"serve": {"root": "public", "mode": "safe"}}\n'
        )

        var args: List[String] = [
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
        ]
        var env = Dict[String, String]()
        env["API_TOKEN"] = "top-secret"
        env["SVC_SERVE__ROUTES__API__TARGET"] = "127.0.0.1:9000"
        env["SVC_SERVE__PROT"] = "9999"

        var out = clic.parse_from[ServiceCli](args, env, cwd=String(tmp))
        assert_true(out.is_run())
        ref cli = out.value()
        assert_equal(cli.verbosity.level, LogLevel.DEBUG)
        assert_true(cli.verbosity.level > LogLevel.INFO)
        assert_equal(cli.color, Color.ALWAYS)
        assert_true(cli.color.use_color(False))
        var no_color_env = Dict[String, String]()
        no_color_env["NO_COLOR"] = "1"
        assert_false(
            Color.AUTO.use_color(
                True, Optional[Dict[String, String]](no_color_env^)
            )
        )
        assert_equal(cli.fmt, Format.JSON)
        assert_equal(cli.token.value.expose(), "top-secret")
        assert_equal(String(cli.token.value), '"<redacted>"')
        assert_true(Bool(cli.unset))
        assert_equal(cli.unset.value(), "draft")
        assert_equal(len(out.warnings), 1)
        assert_equal(out.warnings[0].kind, "unknown_env")
        assert_true(Bool(out.warnings[0].origin))
        assert_equal(out.warnings[0].origin.value(), "env SVC_SERVE__PROT")
        assert_true("SVC_SERVE__PORT" in out.warnings[0].message)
        assert_true("SVC_SERVE__PORT" in String(out.warnings[0]))

        assert_true(cli.cmd.is_a[Serve]())
        var serve = cli.cmd.get[Serve]()
        assert_equal(serve.port.value, UInt16(7000))
        assert_equal(serve.mode.value, "safe")
        assert_true(Bool(serve.root))
        assert_equal(serve.root.value().value, String(sub_dir / "public"))
        var routes = ordered(serve.routes.value, serve.order)
        assert_equal(len(routes), 2)
        assert_equal(routes[0].target.value, "127.0.0.1:9000")
        assert_equal(routes[1].target.value, "127.0.0.1:80")
        assert_true(routes[1].tls)

        # Built-in meta-actions honor `Meta(prefix="clic", unset="clear", no_interactive=disabled)`.
        var help_args: List[String] = ["--help"]
        var help_out = clic.parse_from[ServiceCli](help_args, cwd=String(tmp))
        assert_true(help_out.is_exit())
        assert_equal(help_out.code, EXIT_OK)
        assert_true("--clear <path>" in help_out.stdout)
        assert_true("--clic-print-config" in help_out.stdout)
        assert_false("--clic-no-interactive" in help_out.stdout)

        var print_args: List[String] = ["--clic-print-config", "serve"]
        var print_env = Dict[String, String]()
        print_env["API_TOKEN"] = "top-secret"
        var print_out = clic.parse_from[ServiceCli](
            print_args, print_env, cwd=String(tmp)
        )
        assert_true(print_out.is_exit())
        assert_true('token = "<redacted>"' in print_out.stdout)
        assert_false("top-secret" in print_out.stdout)

        var tpl_args: List[String] = ["--clic-print-default-config"]
        var tpl_out = clic.parse_from[ServiceCli](tpl_args, cwd=String(tmp))
        assert_true(tpl_out.is_exit())
        assert_true("[serve]" in tpl_out.stdout)

        var comp_args: List[String] = ["--clic-completions", "bash"]
        var comp_out = clic.parse_from[ServiceCli](comp_args, cwd=String(tmp))
        assert_true(comp_out.is_exit())
        assert_true("complete -F _svc_completions svc" in comp_out.stdout)

        # Secret passed on CLI returns structured `ClicError` without leaking the value.
        var bad_args: List[String] = ["--token=NEVER_LEAK_THIS", "status"]
        var bad_out = clic.parse_from[ServiceCli](bad_args, cwd=String(tmp))
        assert_true(bad_out.is_err())
        assert_equal(bad_out.err.kind, "operation")
        assert_false("NEVER_LEAK_THIS" in bad_out.err.message)
    finally:
        _cleanup(tmp)


# ---------------------------------------------------------------------------
# 2. Override syntaxes: `bare` and `both`
# ---------------------------------------------------------------------------


@fieldwise_init
struct BareTool(ClicCommand, Copyable, Defaultable, Deinitable):
    var port: Opt[UInt16, short="p", default=UInt16(8080)]
    var unset: Optional[String]
    var help: Bool
    var tags: Opt[List[String], default_empty=True]
    var routes: Opt[Map[Route], default_empty=True]
    var target: Opt[Optional[String], positional=True]

    @staticmethod
    def clic_command() -> Command:
        return Command(name="kv", overrides="bare")


@fieldwise_init
struct BothTool(ClicCommand, Copyable, Defaultable, Deinitable):
    var port: Opt[Int, default=8080]
    var routes: Opt[Map[Route], default_empty=True]
    var extra: Opt[List[String], positional=True, default_empty=True]

    @staticmethod
    def clic_command() -> Command:
        return Command(name="both", overrides="both")


def test_overrides_bare_and_both_syntaxes() raises:
    var bare_args: List[String] = [
        "port=9000",
        "unset=user-val",
        "help=true",
        "tags=a",
        "tags=b",
        'routes."api.v1".target=10.0.0.1:443',
        "https://example.com/?a=1",
    ]
    var out = clic.parse_from[BareTool](bare_args)
    assert_true(out.is_run())
    assert_equal(out.value().port.value, UInt16(9000))
    assert_equal(out.value().unset.value(), "user-val")
    assert_true(out.value().help)
    assert_equal(len(out.value().tags.value), 2)
    assert_equal(out.value().tags.value[0], "a")
    assert_equal(out.value().tags.value[1], "b")
    assert_equal(
        out.value().routes.value.get("api.v1").target.value, "10.0.0.1:443"
    )
    assert_equal(out.value().target.value.value(), "https://example.com/?a=1")

    # `--port` is rejected with structured `ClicError` (`usage`, exit 2) and hint.
    var flag_args: List[String] = ["--port", "80"]
    var flag_out = clic.parse_from[BareTool](flag_args)
    assert_true(flag_out.is_err())
    assert_equal(flag_out.err.kind, "usage")
    assert_equal(flag_out.err.exit_code, EXIT_USAGE)
    assert_true("port=<value>" in flag_out.err.message)

    # `overrides="both"` mixes flags, bare overrides, and unknown `k=v` positionals.
    var both_args: List[String] = [
        "--port",
        "3000",
        "routes.web.target=127.0.0.1:80",
        "foo=bar",
    ]
    var both_out = clic.parse_from[BothTool](both_args)
    assert_true(both_out.is_run())
    assert_equal(both_out.value().port.value, 3000)
    assert_equal(
        both_out.value().routes.value.get("web").target.value, "127.0.0.1:80"
    )
    assert_equal(len(both_out.value().extra.value), 1)
    assert_equal(both_out.value().extra.value[0], "foo=bar")


# ---------------------------------------------------------------------------
# 3. Custom ConfigFormat, custom Prompter, live Mojo validator, tuples, validate()
# ---------------------------------------------------------------------------


def must_be_even(n: Int) raises:
    if n % 2 != 0:
        raise Error(String(n) + " must be even")


def parse_kv_format(text: String, name: String) raises -> String:
    var parts = List[String]()
    var lines = text.split("\n")
    for i in range(len(lines)):
        var line = String(lines[i].strip())
        if line.byte_length() == 0:
            continue
        var eq = line.find("=")
        if eq >= 0:
            var k = String(line[byte=0:eq].strip())
            var v = String(line[byte = eq + 1 :].strip())
            parts.append(json_quote(k) + ":" + json_quote(v))
    var out = String("{")
    for i in range(len(parts)):
        if i > 0:
            out += ","
        out += parts[i]
    out += "}"
    return out


struct _PromptState(Copyable, Deinitable):
    var answers: List[String]
    var cursor: Int
    var errors: List[String]
    var secret_count: Int

    def __init__(out self, var answers: List[String]):
        self.answers = answers^
        self.cursor = 0
        self.errors = List[String]()
        self.secret_count = 0


def _rec_prompt_line(
    mut st: _PromptState, prompt: String
) raises -> Optional[String]:
    if st.cursor >= len(st.answers):
        return None
    var ans = st.answers[st.cursor]
    st.cursor += 1
    return Optional[String](ans)


def _rec_prompt_secret(
    mut st: _PromptState, prompt: String
) raises -> Optional[String]:
    st.secret_count += 1
    return _rec_prompt_line(st, prompt)


def _rec_report_error(mut st: _PromptState, msg: String):
    st.errors.append(msg)


@fieldwise_init
struct Auth(Copyable, Defaultable, Deinitable):
    var token: Optional[String]
    var refresh: Opt[Bool, requires="token"]


@fieldwise_init
struct Wizard(ClicCommand, Copyable, Defaultable, Deinitable):
    var workers: Opt[Int, min=2, max=16, validate=must_be_even]
    var pin: Opt[Secret[Int], min=100, prompt=True]
    var mode: Opt[String, choices="fast,safe", default="fast"]
    var alpha: Opt[Optional[String], conflicts_with="beta"]
    var beta: Optional[String]
    var auth: Flatten[Auth]
    var note: Optional[Written]
    var root: Optional[Path]
    var pair: Opt[Tup[String, Int], default=Tup[String, Int]((String("a"), 1))]
    var routes: Opt[Map[Route], default_empty=True]
    var backups: Opt[Seq[Route], default_empty=True]
    var fallback: Maybe[Route]

    @staticmethod
    def clic_command() -> Command:
        return Command(name="wiz", interactive=True)


def test_custom_format_prompter_live_validator_tuples_and_direct_validate() raises:
    var tmp = _make_temp_dir("wiz")
    try:
        var cfg_dir = tmp / "cfg"
        makedirs(cfg_dir, exist_ok=True)
        (cfg_dir / "base.kv").write_text("root = data\n")

        # 1. Custom Prompter + custom FormatSpec + live re-prompting on BOTH
        #    declarative bounds (`99`) AND Mojo `validate=must_be_even` (`5` -> `4`)!
        var ans: List[String] = ["99", "5", "4", "4242"]
        var state = ArcPointer(_PromptState(ans^))
        var prompter = PrompterSpec.with_state(
            state,
            prompt_line=_rec_prompt_line,
            prompt_secret=_rec_prompt_secret,
            report_error=_rec_report_error,
        )
        var kv_exts: List[String] = ["kv"]
        var opts = (
            ParseOptions()
            .with_cwd(String(tmp))
            .with_format(FormatSpec(kv_exts^, parse_kv_format))
            .with_prompter(prompter^)
        )
        var p_args: List[String] = [
            "-c",
            "cfg/base.kv",
            "--note",
            "hello.txt",
            "--pair",
            '["x", 2]',
            "--fallback.target=127.0.0.1:8081",
        ]
        var prompted = clic.parse_from[Wizard](p_args, options=opts)
        assert_true(prompted.is_run())
        assert_equal(prompted.value().workers.value, 4)
        assert_equal(prompted.value().pin.value.expose(), 4242)
        assert_equal(
            prompted.value().root.value().value, String(cfg_dir / "data")
        )
        assert_equal(prompted.value().note.value().text, "hello.txt")
        assert_equal(
            prompted.value().note.value().resolve(), String(tmp / "hello.txt")
        )
        assert_equal(prompted.value().pair.value.values[0], "x")
        assert_equal(prompted.value().pair.value.values[1], 2)
        assert_equal(
            prompted.value().fallback.value().target.value, "127.0.0.1:8081"
        )
        assert_equal(len(state[].errors), 2)
        assert_true("at most 16" in state[].errors[0])
        assert_true("5 must be even" in state[].errors[1])
        assert_equal(state[].secret_count, 1)

        # 2. Direct Mojo instantiation + `clic.validate()` passes when valid.
        var good_routes = Map[Route]()
        good_routes.set("web", Route(target=String("127.0.0.1:80"), tls=False))
        var good_backups = Seq[Route]()
        good_backups.append(Route(target=String("127.0.0.1:81"), tls=True))
        var valid = Wizard(
            workers=4,
            pin=Secret[Int](4242),
            mode=String("fast"),
            alpha=Optional[String]("a"),
            beta=None,
            auth=Auth(token=Optional[String]("tok"), refresh=True),
            note=None,
            root=None,
            pair=Tup[String, Int]((String("ok"), 1)),
            routes=good_routes^,
            backups=good_backups^,
            fallback=Maybe[Route](
                Route(target=String("127.0.0.1:82"), tls=False)
            ),
        )
        clic.validate(valid)

        # 3. Direct instantiation with multiple violations runs declarative + custom Mojo validator & redacts secret.
        var bad_routes = Map[Route]()
        bad_routes.set("web", Route(target=String(""), tls=False))
        var invalid = Wizard(
            workers=17,
            pin=Secret[Int](42),
            mode=String("fassst"),
            alpha=Optional[String]("a"),
            beta=Optional[String]("b"),
            auth=Auth(token=None, refresh=True),
            note=None,
            root=None,
            pair=Tup[String, Int]((String("ok"), 1)),
            routes=bad_routes^,
            backups=Seq[Route](),
            fallback=Maybe[Route](),
        )
        var checked = clic.check(invalid)
        assert_true(Bool(checked))
        ref err = checked.value()
        assert_equal(err.kind, "validation")
        assert_false("42" in err.message)
        assert_true("value 17 must be at most 16" in err.message)
        assert_true("17 must be even" in err.message)
        assert_true("value must be at least 100" in err.message)
        assert_true(
            "`alpha` cannot be used together with `beta`" in err.message
        )
        assert_true("`refresh` requires `token` to be set" in err.message)
        assert_true("value must not be empty" in err.message)
        assert_true("did you mean `fast`" in err.message)

        # `clic.validate()` raises typed `ClicError` preserving kind, exit_code, and issues.
        var threw = False
        try:
            clic.validate(invalid)
        except e:
            threw = True
            assert_equal(e.kind, "validation")
            assert_true(len(e.issues) > 0)
            assert_true("17 must be even" in String(e))
        assert_true(threw)
    finally:
        _cleanup(tmp)


# ---------------------------------------------------------------------------
# 4. Algebraic `ValueEnum` (unit, newtype, struct payloads) & 5-variant `Subcommand`
# ---------------------------------------------------------------------------


@fieldwise_init
struct Local(Copyable, Defaultable, Deinitable):
    pass


@fieldwise_init
struct Remote(ClicVariant, Copyable, Defaultable, Deinitable):
    var url: String

    @staticmethod
    def clic_variant() -> VariantInfo:
        return VariantInfo(newtype=True)


@fieldwise_init
struct Ssh(Copyable, Defaultable, Deinitable):
    var host: Opt[String, non_empty=True]
    var port: Opt[UInt16, min=1, max=65535, default=UInt16(22)]


@fieldwise_init
struct Deploy(ClicCommand, Copyable, Defaultable, Deinitable):
    var target: Opt[
        ValueEnum[Local, Remote, Ssh],
        default=ValueEnum[Local, Remote, Ssh].of(Local()),
    ]

    @staticmethod
    def clic_command() -> Command:
        return Command(name="deploy")


@fieldwise_init
struct Sub1(Copyable, Defaultable, Deinitable):
    pass


@fieldwise_init
struct Sub2(Copyable, Defaultable, Deinitable):
    pass


@fieldwise_init
struct Sub3(Copyable, Defaultable, Deinitable):
    pass


@fieldwise_init
struct Sub4(Copyable, Defaultable, Deinitable):
    pass


@fieldwise_init
struct Sub5(Copyable, Defaultable, Deinitable):
    var tag: Opt[String, default="fifth"]


@fieldwise_init
struct ManySubs(ClicCommand, Copyable, Defaultable, Deinitable):
    var cmd: Subcommand[Sub1, Sub2, Sub3, Sub4, Sub5]

    @staticmethod
    def clic_command() -> Command:
        return Command(name="many")


def test_value_enums_and_unbounded_subcommands() raises:
    var tmp = _make_temp_dir("enums")
    try:
        # Unit variant
        var u_args: List[String] = ["--target", "local"]
        var u_out = clic.parse_from[Deploy](u_args)
        assert_true(u_out.is_run())
        assert_true(u_out.value().target.value.is_a[Local]())
        assert_equal(u_out.value().target.value.active_name(), "local")

        # Newtype variant via inline table
        var r_args: List[String] = [
            "--target",
            '{ remote = "https://api.example.com" }',
        ]
        var r_out = clic.parse_from[Deploy](r_args)
        assert_true(r_out.is_run())
        assert_true(r_out.value().target.value.is_a[Remote]())
        assert_equal(
            r_out.value().target.value.get[Remote]().url,
            "https://api.example.com",
        )

        # Struct variant via TOML config file
        (tmp / "deploy.toml").write_text(
            '[target.ssh]\nhost = "prod.internal"\nport = 2222\n'
        )
        var s_args: List[String] = ["-c", "deploy.toml"]
        var s_out = clic.parse_from[Deploy](s_args, cwd=String(tmp))
        assert_true(s_out.is_run())
        assert_true(s_out.value().target.value.is_a[Ssh]())
        var ssh = s_out.value().target.value.get[Ssh]()
        assert_equal(ssh.host.value, "prod.internal")
        assert_equal(ssh.port.value, UInt16(2222))

        # Direct `clic.validate` recurses into struct variant payload constraints.
        var ok_deploy = Deploy(
            target=ValueEnum[Local, Remote, Ssh].of(
                Ssh(host=String("ok"), port=UInt16(22))
            )
        )
        clic.validate(ok_deploy)
        var bad_deploy = Deploy(
            target=ValueEnum[Local, Remote, Ssh].of(
                Ssh(host=String(""), port=UInt16(0))
            )
        )
        var enum_err = clic.check(bad_deploy)
        assert_true(Bool(enum_err))
        assert_equal(enum_err.value().kind, "validation")
        assert_true("value must not be empty" in enum_err.value().message)
        assert_true("at least 1" in enum_err.value().message)

        # Variadic `Subcommand` handles 5+ variants with no fixed cap.
        var m_args: List[String] = ["sub5", "--tag", "five"]
        var m_out = clic.parse_from[ManySubs](m_args)
        assert_true(m_out.is_run())
        assert_true(m_out.value().cmd.is_a[Sub5]())
        assert_equal(m_out.value().cmd.get[Sub5]().tag.value, "five")
    finally:
        _cleanup(tmp)


# ---------------------------------------------------------------------------
# 5. `ordered()` helper & exit code helpers
# ---------------------------------------------------------------------------


def test_ordered_and_exit_helpers() raises:
    assert_equal(exit_exited(-5), 255)
    assert_equal(exit_exited(-1), 255)
    assert_equal(exit_exited(0), 0)
    assert_equal(exit_exited(42), 42)
    assert_equal(exit_exited(255), 255)
    assert_equal(exit_exited(300), 255)
    assert_equal(exit_signaled(2), 130)
    assert_equal(exit_signaled(9), 137)
    assert_equal(exit_signaled(0), 255)
    assert_equal(exit_signaled(-9), 255)
    assert_equal(exit_signaled(200), 255)

    var mapping = Map[Int]()
    mapping.set("web", 1)
    mapping.set("api", 2)
    mapping.set("admin", 3)

    var ord_keys: List[String] = ["api", "web"]
    var got = ordered(mapping, Optional[List[String]](ord_keys^))
    assert_equal(len(got), 2)
    assert_equal(got[0], 2)
    assert_equal(got[1], 1)

    var single = Map[Int]()
    single.set("only", 9)
    var single_got = ordered(single, None)
    assert_equal(len(single_got), 1)
    assert_equal(single_got[0], 9)

    var amb_msg = String()
    try:
        _ = ordered(mapping, None)
    except e:
        amb_msg = String(e)
    assert_true("are several" in amb_msg)

    var dup_msg = String()
    try:
        var dup_keys: List[String] = ["web", "web"]
        _ = ordered(mapping, Optional[List[String]](dup_keys^))
    except e:
        dup_msg = String(e)
    assert_true("in the order twice" in dup_msg)


# ---------------------------------------------------------------------------
# 6. Nested subcommands, YAML config, custom subcommand name, collision check
# ---------------------------------------------------------------------------


@fieldwise_init
struct Migrate(ClicSubcommand, Copyable, Defaultable, Deinitable):
    var dry_run: Bool
    var steps: Opt[Int, default=1]

    @staticmethod
    def clic_subcommand() -> SubcommandInfo:
        return SubcommandInfo(
            name="run-migration", about="Run database migration."
        )


@fieldwise_init
struct Db(Copyable, Defaultable, Deinitable):
    var action: Subcommand[Migrate]


@fieldwise_init
struct DbCli(ClicCommand, Copyable, Defaultable, Deinitable):
    var cmd: Subcommand[Db]

    @staticmethod
    def clic_command() -> Command:
        return Command(name="dbctl", version="1.0.0")


@fieldwise_init
struct BadCli(ClicCommand, Copyable, Defaultable, Deinitable):
    var config: Opt[String, default="x"]

    @staticmethod
    def clic_command() -> Command:
        return Command(name="bad")


def test_nested_subcommands_yaml_and_schema_collision_checks() raises:
    var tmp = _make_temp_dir("yaml")
    try:
        (tmp / "db.yaml").write_text("db:\n  run_migration:\n    steps: 3\n")
        var args: List[String] = [
            "-c",
            "db.yaml",
            "db",
            "run-migration",
            "--dry-run",
        ]
        var out = clic.parse_from[DbCli](args, cwd=String(tmp))
        assert_true(out.is_run())
        assert_equal(out.value().cmd.active_name(), "db")
        var db = out.value().cmd.get[Db]()
        assert_equal(db.action.active_name(), "run-migration")
        var mig = db.action.get[Migrate]()
        assert_true(mig.dry_run)
        assert_equal(mig.steps.value, 3)

        var direct = DbCli(
            cmd=Subcommand[Db].of(
                Db(
                    action=Subcommand[Migrate].of(
                        Migrate(dry_run=True, steps=2)
                    )
                )
            )
        )
        clic.validate(direct)

        # Colliding built-in flag returns structured `ClicError` (`usage`).
        var bad_out = clic.parse_from[BadCli](List[String]())
        assert_true(bad_out.is_err())
        assert_equal(bad_out.err.kind, "usage")
        assert_true("collides with built-in `--config`" in bad_out.err.message)
    finally:
        _cleanup(tmp)


# ---------------------------------------------------------------------------
# 7. Process entrypoints `clic.parse` / `clic.parse_details` & `mojo/README.md`
# ---------------------------------------------------------------------------


def test_process_entrypoint_and_readme_example() raises:
    var tmp = _make_temp_dir("proc")
    try:
        var script = tmp / "echo_cli.mojo"
        script.write_text(
            "import clic\nfrom clic import ClicCommand, Command,"
            " Opt\n@fieldwise_init\nstruct Echo(Copyable, Deinitable,"
            ' Defaultable, ClicCommand):\n    var port: Opt[Int, short="p",'
            ' min=1, default=8080]\n    var msg: Opt[String, default="hi"]\n   '
            " @staticmethod\n    def clic_command() -> Command:\n        return"
            ' Command(name="echo", version="1.0.0")\ndef main() raises:\n   '
            " var parsed = clic.parse_details[Echo]()\n   "
            ' print(String(parsed.value.port.value) + ":" +'
            " parsed.value.msg.value)\n"
        )
        var bin = tmp / "echo_cli"
        _ = sh_run(
            "mojo build -I mojo '"
            + String(script)
            + "' -o '"
            + String(bin)
            + "'"
        )

        var ok_out = sh_run("ECHO_MSG=hello '" + String(bin) + "' -p 9000")
        assert_equal(ok_out, "9000:hello")

        var ver_out = sh_run("'" + String(bin) + "' --version")
        assert_equal(ver_out, "echo 1.0.0")

        var bad_out = sh_run(
            "out=$('"
            + String(bin)
            + '\' --prot 9000 2>&1); rc=$?; echo "$rc:$out"'
        )
        assert_true(bad_out.startswith("2:"))
        assert_true("did you mean `--port`" in bad_out)
        assert_true("Usage: echo [OPTIONS]" in bad_out)
        assert_true("For more information, try 'echo --help'." in bad_out)
        assert_true("Built-in options:" not in bad_out)

        var bad_val_out = sh_run(
            "out=$('"
            + String(bin)
            + '\' -p 0 2>&1); rc=$?; echo "$rc:$out"'
        )
        assert_true(bad_val_out.startswith("1:"))
        assert_true("Usage:" not in bad_val_out)

        # Planting `target/release/libclic_ffi.*` in CWD must NOT be loaded.
        var planted_dir = tmp / "target" / "release"
        makedirs(planted_dir, exist_ok=True)
        (planted_dir / "libclic_ffi.so").write_text("dummy")
        (planted_dir / "libclic_ffi.dylib").write_text("dummy")
        var no_cwd = sh_run(
            "out=$(cd '"
            + String(tmp)
            + "' && env -u CLIC_FFI_LIB '"
            + String(bin)
            + '\' -p 9000 2>&1); rc=$?; echo "$rc:$out"'
        )
        assert_true(not no_cwd.startswith("0:"))
        assert_true("could not find `libclic_ffi`" in no_cwd)

        # Execute both examples directly from `mojo/README.md`.
        var readme = OsPath("mojo/README.md").read_text()
        var marker = String("```mojo\n")
        var start_idx = readme.find(marker)
        assert_true(start_idx >= 0)
        var body_start = start_idx + marker.byte_length()
        var rest = String(readme[byte=body_start:])
        var end_idx = rest.find("\n```")
        assert_true(end_idx >= 0)
        var code = String(rest[byte=0:end_idx]) + "\n"

        var example = tmp / "svc.mojo"
        example.write_text(code)
        var ex_out = sh_run(
            "API_TOKEN=secret mojo -I mojo '"
            + String(example)
            + "' -vv serve -p 9000 --mode safe --routes.web.target=127.0.0.1:80"
        )
        assert_equal(ex_out, 'debug "<redacted>" 9000 safe')

        # Second example (`Job` with payload `ValueEnum`, `Tup`, and `validate`).
        var after_first = String(rest[byte = end_idx + 4 :])
        var start2 = after_first.find(marker)
        assert_true(start2 >= 0)
        var rest2 = String(after_first[byte = start2 + marker.byte_length() :])
        var end2 = rest2.find("\n```")
        assert_true(end2 >= 0)
        var code2 = (
            String(rest2[byte=0:end2])
            + "\ndef main() raises:\n"
            + "    var job = Job(\n"
            + "        workers=4,\n"
            + "        target=ValueEnum[Local, Remote, Ssh].of(\n"
            + '            Ssh(host=String("box"), port=UInt16(22))\n'
            + "        ),\n"
            + '        pair=Tup[String, Int]((String("a"), 1)),\n'
            + "    )\n"
            + "    clic.validate(job)\n"
            + "    print(job.target.get[Ssh]().host.value)\n"
        )
        var example2 = tmp / "job.mojo"
        example2.write_text(code2)
        var ex2_out = sh_run("mojo -I mojo '" + String(example2) + "'")
        assert_equal(ex2_out, "box")
    finally:
        _cleanup(tmp)


# ---------------------------------------------------------------------------
# 8. Source controls (`no_cli`/`no_config`/`no_env` + opt-ins) & remaps
# ---------------------------------------------------------------------------


@fieldwise_init
struct NoCfgCmd(Copyable, Deinitable, Defaultable, ClicCommand):
    var config: Opt[String, short="c", default="ok"]

    @staticmethod
    def clic_command() -> Command:
        return Command(name="nocfg", no_config=True)


@fieldwise_init
struct RemapFwd(Copyable, Deinitable, Defaultable):
    var listen: Opt[String, default="0.0.0.0:0"]
    var to: Opt[String, default="127.0.0.1:80"]


@fieldwise_init
struct RemapOther(Copyable, Deinitable, Defaultable):
    var host: Opt[String, default="localhost"]


@fieldwise_init
struct RemapProxy(Copyable, Deinitable, Defaultable, ClicCommand):
    var forwards: Map[RemapFwd]
    var other: RemapOther
    var env_only_opt: Opt[String, no_cli=True, no_config=True, default="d"]

    @staticmethod
    def clic_command() -> Command:
        var remaps = List[Remap]()
        remaps.append(
            Remap("forwards.web.to", "to", short="t", exclusive=True)
        )
        remaps.append(Remap("forwards.{1}.{2}", "other.{2}.{1}"))
        return Command(name="proxy", remaps=remaps)


@fieldwise_init
struct BadRemapOther(Copyable, Deinitable, Defaultable):
    var to: Opt[String, default=""]


@fieldwise_init
struct BadRemapProxy(Copyable, Deinitable, Defaultable, ClicCommand):
    var forwards: Map[RemapFwd]
    var other: BadRemapOther

    @staticmethod
    def clic_command() -> Command:
        var remaps = List[Remap]()
        remaps.append(Remap("forwards.{1}.{2}", "other.{2}.{1}"))
        return Command(name="badproxy", remaps=remaps)


@fieldwise_init
struct RedactedMojoApp(Copyable, Deinitable, Defaultable, ClicCommand):
    var verbosity: Verbosity
    var ephemeral: Opt[Optional[String], no_config=True]
    var token: Opt[Secret[String], env="SECMOJO_TOKEN"]

    @staticmethod
    def clic_command() -> Command:
        return Command(name="secmojo", redacted=String("__MASK__"))


@fieldwise_init
struct BadRedactedMojoApp(Copyable, Deinitable, Defaultable, ClicCommand):
    var name: Opt[String, default="ok"]

    @staticmethod
    def clic_command() -> Command:
        return Command(name="badred", redacted=String(""))


def test_source_controls_and_remaps() raises:
    # 1. Global `no_config` without opt-ins frees `-c`/`--config`.
    var args1: List[String] = ["-c", "mine"]
    var out1 = clic.parse_from[NoCfgCmd](args1)
    assert_true(out1.is_run())
    assert_equal(out1.value().config.value, "mine")

    # 2. Concrete exclusive leaf remap + dynamic `{1}.{2}` => `other.{2}.{1}`
    #    merged into existing static `other` namespace.
    var args2: List[String] = [
        "-t",
        "10.0.0.1:80",
        "--other.listen.api",
        "0.0.0.0:9000",
        "--other.host",
        "edge",
    ]
    var out2 = clic.parse_from[RemapProxy](args2)
    assert_true(out2.is_run())
    assert_equal(out2.value().forwards.get("web").to.value, "10.0.0.1:80")
    assert_equal(
        out2.value().forwards.get("api").listen.value, "0.0.0.0:9000"
    )
    assert_equal(out2.value().other.host.value, "edge")

    # Exclusive canonical CLI path rejected with hint to `--to`.
    var bad_excl: List[String] = ["--forwards.web.to", "nope"]
    var out_excl = clic.parse_from[RemapProxy](bad_excl)
    assert_true(out_excl.is_err())
    assert_equal(out_excl.err.kind, "usage")
    assert_true("--to" in out_excl.err.message)

    # Combined `no_cli=True, no_config=True` rejects CLI flag.
    var bad_cli: List[String] = ["--env-only-opt", "nope"]
    var out_cli = clic.parse_from[RemapProxy](bad_cli)
    assert_true(out_cli.is_err())
    assert_equal(out_cli.err.kind, "usage")

    # Collision against existing static namespace fails schema validation.
    var out_col = clic.parse_from[BadRemapProxy](List[String]())
    assert_true(out_col.is_err())
    assert_equal(out_col.err.kind, "usage")
    assert_true("other.to" in out_col.err.message)

    # Dotted value on plain `--flag=val.with.dot` and `--print-config json`
    # expanding a defaulted nested struct as a table (never `"default"`).
    var args_dot: List[String] = ["--to=10.0.0.1:80"]
    var out_dot = clic.parse_from[RemapProxy](args_dot)
    assert_true(out_dot.is_run())
    assert_equal(out_dot.value().forwards.get("web").to.value, "10.0.0.1:80")
    assert_equal(out_dot.value().other.host.value, "localhost")

    var args_print: List[String] = ["--to=10.0.0.1:80", "--print-config", "json"]
    var out_print = clic.parse_from[RemapProxy](args_print)
    assert_true(out_print.is_exit())
    assert_equal(out_print.code, 0)
    assert_true(': "default"' not in out_print.stdout)
    assert_true('"host": "localhost"' in out_print.stdout)

    # Configurable `redacted` marker, omitting `verbose` and `no_config` from
    # `--print-config`, placeholder rejection on reload vs env override.
    var sec_tmp = _make_temp_dir("mojo-sec-rt")
    try:
        var sec_env = Dict[String, String]()
        sec_env["SECMOJO_TOKEN"] = "<redacted>"
        var sec_print_args: List[String] = [
            "-vv",
            "--ephemeral=tmp",
            "--print-config",
            "json",
        ]
        var sec_printed = clic.parse_from[RedactedMojoApp](
            sec_print_args, sec_env
        )
        assert_true(sec_printed.is_exit())
        assert_equal(sec_printed.code, 0)
        assert_true('"verbose"' not in sec_printed.stdout)
        assert_true("ephemeral" not in sec_printed.stdout)
        assert_true("__MASK__" in sec_printed.stdout)
        assert_true("<redacted>" not in sec_printed.stdout)

        var sec_file = sec_tmp / "sec.json"
        sec_file.write_text(sec_printed.stdout)

        var sec_reload_args: List[String] = ["-c", String(sec_file)]
        var sec_fail = clic.parse_from[RedactedMojoApp](sec_reload_args)
        assert_true(sec_fail.is_err())
        assert_equal(sec_fail.err.kind, "validation")
        assert_true("__MASK__" in sec_fail.err.message)

        var sec_ok = clic.parse_from[RedactedMojoApp](sec_reload_args, sec_env)
        assert_true(sec_ok.is_run())
        assert_equal(sec_ok.value().token.value.expose(), "<redacted>")
        assert_false(Bool(sec_ok.value().ephemeral.value))
    finally:
        _cleanup(sec_tmp)

    var bad_red = clic.parse_from[BadRedactedMojoApp](List[String]())
    assert_true(bad_red.is_err())
    assert_equal(bad_red.err.kind, "usage")
    assert_true("redacted" in bad_red.err.message)


def test_kebab_case_matches_shared_corpus() raises:
    var corpus = OsPath("tests/kebab_cases.tsv").read_text()
    var count = 0
    for line_slice in corpus.split("\n"):
        var line = String(line_slice)
        if "\t" not in line:
            continue
        var parts = line.split("\t")
        var raw = String(parts[0])
        var expected = String(parts[1])
        var actual = clic.to_kebab_case(raw)
        assert_equal(actual, expected)
        assert_equal(clic.to_kebab_case(actual), actual)
        count += 1
    assert_true(count >= 10)
    assert_equal(clic.to_kebab_case("mod.pkg.ÉcoleServe"), "École-serve")

    # Non-ASCII strings must survive JSON encoding across CLI and env.
    var u_args = List[String]()
    u_args.append("--unset")
    u_args.append("café-日本語")
    u_args.append("status")
    var u_env = Dict[String, String]()
    u_env["API_TOKEN"] = "sëcret-🔑"
    var u_res = clic.parse_from[ServiceCli](u_args, u_env)
    assert_true(u_res.is_run())
    assert_equal(u_res.value().unset.value(), "café-日本語")
    assert_equal(u_res.value().token.value.expose(), "sëcret-🔑")


struct RestrictedFlat(ClicSubcommand, Copyable, Defaultable, Deinitable):
    var hidden_from_cli: Opt[String, default = Optional[String]("init")]
    var exposed: Opt[String, cli=True, default = Optional[String]("ok")]

    def __init__(out self):
        self.hidden_from_cli = Opt[String, default = Optional[String]("init")]()
        self.exposed = Opt[String, cli=True, default = Optional[String]("ok")]()

    @staticmethod
    def clic_subcommand() -> SubcommandInfo:
        return SubcommandInfo(no_cli=True)


struct ParityMojoApp(ClicCommand, Copyable, Defaultable, Deinitable):
    var big: Opt[UInt64, default = Optional[UInt64](UInt64(18446744073709551615))]
    var inner: Flatten[RestrictedFlat]

    def __init__(out self):
        self.big = Opt[
            UInt64, default = Optional[UInt64](UInt64(18446744073709551615))
        ]()
        self.inner = Flatten[RestrictedFlat]()

    @staticmethod
    def clic_command() -> Command:
        return Command(name="mparity")


def test_mojo_uint64_max_and_flattened_no_cli() raises:
    # 1. `UInt64` above `i64::MAX` parses via CLI and default cleanly.
    var def_res = clic.parse_from[ParityMojoApp](List[String]())
    assert_true(def_res.is_run())
    assert_equal(def_res.value().big.value, UInt64(18446744073709551615))
    assert_equal(def_res.value().inner.value.hidden_from_cli.value, "init")
    assert_equal(def_res.value().inner.value.exposed.value, "ok")

    var cli_args = List[String]()
    cli_args.append("--big")
    cli_args.append("18446744073709551610")
    cli_args.append("--exposed")
    cli_args.append("yes")
    var cli_res = clic.parse_from[ParityMojoApp](cli_args)
    assert_true(cli_res.is_run())
    assert_equal(cli_res.value().big.value, UInt64(18446744073709551610))
    assert_equal(cli_res.value().inner.value.exposed.value, "yes")

    # 2. Flattening a `no_cli=True` struct keeps non-opt-in fields off the CLI
    #    and attaches a short usage hint on CLI usage errors.
    var bad_args = List[String]()
    bad_args.append("--hidden-from-cli")
    bad_args.append("nope")
    var bad_res = clic.parse_from[ParityMojoApp](bad_args)
    assert_true(bad_res.is_err())
    assert_equal(bad_res.err.kind, "usage")
    assert_true(Bool(bad_res.err.help))
    assert_equal(
        bad_res.err.help.value(),
        "Usage: mparity [OPTIONS]\n\nFor more information, try 'mparity --help'.\n",
    )
    assert_true("Usage:" not in String(bad_res.err))

    # 3. Missing/unknown subcommands attach full help at that level; non-CLI errors stay silent.
    var svc_env = Dict[String, String]()
    svc_env["API_TOKEN"] = "tok"
    var help_args = List[String]()
    help_args.append("--help")
    var svc_help = clic.parse_from[ServiceCli](help_args, svc_env)
    assert_true(svc_help.is_exit())

    var missing_sub = clic.parse_from[ServiceCli](List[String](), svc_env)
    assert_true(missing_sub.is_err())
    assert_equal(missing_sub.err.exit_code, clic.EXIT_USAGE)
    assert_true(Bool(missing_sub.err.help))
    assert_equal(missing_sub.err.help.value(), svc_help.stdout)
    assert_true("Usage:" not in String(missing_sub.err))

    var unknown_sub_args = List[String]()
    unknown_sub_args.append("bogus")
    var unknown_sub = clic.parse_from[ServiceCli](unknown_sub_args, svc_env)
    assert_true(unknown_sub.is_err())
    assert_equal(unknown_sub.err.exit_code, clic.EXIT_USAGE)
    assert_true(Bool(unknown_sub.err.help))
    assert_equal(unknown_sub.err.help.value(), svc_help.stdout)

    var bad_port_args = List[String]()
    bad_port_args.append("serve")
    bad_port_args.append("--port")
    bad_port_args.append("0")
    var bad_port = clic.parse_from[ServiceCli](bad_port_args, svc_env)
    assert_true(bad_port.is_err())
    assert_equal(bad_port.err.kind, "validation")
    assert_true(not Bool(bad_port.err.help))


struct NoNegNested(Copyable, Defaultable, Deinitable):
    var host: Opt[String, default = Optional[String]("localhost")]
    var tls: Bool

    def __init__(out self):
        self.host = Opt[String, default = Optional[String]("localhost")]()
        self.tls = False


struct NoNegMojoApp(ClicCommand, Copyable, Defaultable, Deinitable):
    var proxy: Opt[Bool, no_negate=True]
    var no_proxy: Optional[String]
    var no_cache: Opt[Bool, no_negate=True]
    var nested: NoNegNested

    def __init__(out self):
        self.proxy = Opt[Bool, no_negate=True]()
        self.no_proxy = None
        self.no_cache = Opt[Bool, no_negate=True]()
        self.nested = NoNegNested()

    @staticmethod
    def clic_command() -> Command:
        return Command(name="mnoneg")


def test_mojo_no_negate_dotted_bool_and_inline_merge() raises:
    var args: List[String] = [
        "--proxy",
        "--no-proxy",
        "local",
        "--no-cache",
        "--nested.host=db",
        "--nested={ tls = true }",
    ]
    var ok = clic.parse_from[NoNegMojoApp](args)
    assert_true(ok.is_run())
    assert_true(ok.value().proxy.value)
    assert_equal(ok.value().no_proxy.value(), "local")
    assert_true(ok.value().no_cache.value)
    assert_equal(ok.value().nested.host.value, "db")
    assert_true(ok.value().nested.tls)

    var bare_args: List[String] = ["--nested.tls"]
    var bare = clic.parse_from[NoNegMojoApp](bare_args)
    assert_true(bare.is_run())
    assert_true(bare.value().nested.tls)

    var bad_neg_args: List[String] = ["--no-no-cache"]
    var bad_neg = clic.parse_from[NoNegMojoApp](bad_neg_args)
    assert_true(bad_neg.is_err())
    assert_equal(bad_neg.err.kind, "usage")


struct NeedSecretMojo(ClicCommand, Copyable, Defaultable, Deinitable):
    var token: Secret[String]

    def __init__(out self):
        self.token = Secret[String]()

    @staticmethod
    def clic_command() -> Command:
        return Command(name="msecprompt", interactive=True)


def _line_only_prompt(prompt: String) raises -> Optional[String]:
    return Optional[String]("should-not-be-called")


def test_mojo_prompt_secret_fails_closed() raises:
    var opts = ParseOptions(
        prompter=PrompterSpec(prompt_line=_line_only_prompt)
    )
    var res = clic.parse_from[NeedSecretMojo](List[String](), options=opts)
    assert_true(res.is_err())
    assert_equal(res.err.kind, "io")
    assert_true("secret prompting is not supported" in res.err.message)


struct FlatNoConfigMojo(ClicSubcommand, Copyable, Defaultable, Deinitable):
    var no_cfg_val: Opt[String, default = Optional[String]("ok")]

    def __init__(out self):
        self.no_cfg_val = Opt[String, default = Optional[String]("ok")]()

    @staticmethod
    def clic_subcommand() -> SubcommandInfo:
        return SubcommandInfo(no_config=True)


struct Pr14MojoApp(ClicCommand, Copyable, Defaultable, Deinitable):
    var ratio: Opt[Float64, default = Optional[Float64](1.5)]
    var bounded: Opt[Optional[Float64], min_float=0.0]
    var flat: Flatten[FlatNoConfigMojo]
    var port: UInt16

    def __init__(out self):
        self.ratio = Opt[Float64, default = Optional[Float64](1.5)]()
        self.bounded = Opt[Optional[Float64], min_float=0.0]()
        self.flat = Flatten[FlatNoConfigMojo]()
        self.port = UInt16(0)

    @staticmethod
    def clic_command() -> Command:
        return Command(name="mpr14", interactive=True)


def test_mojo_abi_v2_floats_no_config_and_prompting() raises:
    # 1. Non-finite floats decode properly instead of turning into null.
    var pos_inf = Float64(1.0) / Float64(0.0)
    var inf_args: List[String] = ["--ratio=inf", "--port", "80"]
    var inf_res = clic.parse_from[Pr14MojoApp](inf_args)
    assert_true(inf_res.is_run())
    assert_true(inf_res.value().ratio.value == pos_inf)

    var ninf_args: List[String] = ["--ratio=-inf", "--port", "80"]
    var ninf_res = clic.parse_from[Pr14MojoApp](ninf_args)
    assert_true(ninf_res.is_run())
    assert_true(ninf_res.value().ratio.value == -pos_inf)

    var nan_args: List[String] = ["--ratio=nan", "--port", "80"]
    var nan_res = clic.parse_from[Pr14MojoApp](nan_args)
    assert_true(nan_res.is_run())
    assert_true(nan_res.value().ratio.value != nan_res.value().ratio.value)
    assert_false(Bool(nan_res.value().bounded.value))

    # Direct `check()` rejects `NaN` when `min_float=0.0` is set.
    var bad_nan = Pr14MojoApp()
    bad_nan.port = UInt16(80)
    bad_nan.bounded.value = Optional[Float64](Float64(0.0) / Float64(0.0))
    var nan_err = clic.check(bad_nan)
    assert_true(Bool(nan_err))
    assert_equal(nan_err.value().kind, "validation")

    # 2. Flattened `no_config=True` rejects config-file entries during materialization.
    var tmp = OsPath("/tmp/clic-mojo-pr14-nocfg")
    _cleanup(tmp)
    makedirs(tmp)
    try:
        var cfg = tmp / "bad.toml"
        cfg.write_text('no_cfg_val = "from-file"\n')
        var cfg_args: List[String] = ["-c", String(cfg), "--port", "80"]
        var cfg_res = clic.parse_from[Pr14MojoApp](cfg_args)
        assert_true(cfg_res.is_err())
        assert_equal(cfg_res.err.kind, "operation")
    finally:
        _cleanup(tmp)

    # 3. Interactive prompt validation rejects `u16` overflow and negative values.
    var mocks: List[String] = ["70000", "-1", "443"]
    var prompted = clic.parse_from[Pr14MojoApp](
        List[String](), mock_prompts=mocks^
    )
    assert_true(prompted.is_run())
    assert_equal(prompted.value().port, UInt16(443))


struct SpanSec(Copyable, Defaultable, Deinitable, Equatable):
    var secs: Int

    def __init__(out self):
        self.secs = 0

    def __init__(out self, secs: Int):
        self.secs = secs

    def __eq__(self, other: Self) -> Bool:
        return self.secs == other.secs


def _parse_span_sec(raw: String) raises -> SpanSec:
    if raw.endswith("s"):
        return SpanSec(Int(atol(String(raw[byte=0 : raw.byte_length() - 1]))))
    if raw.endswith("m"):
        return SpanSec(
            Int(atol(String(raw[byte=0 : raw.byte_length() - 1]))) * 60
        )
    raise Error("expected `<n>s` or `<n>m`, got `" + raw + "`")


def _check_max_span(v: SpanSec) raises:
    if v.secs > 3600:
        raise Error("duration cannot exceed 1h")


struct CustomParserMojoApp(ClicCommand, Copyable, Defaultable, Deinitable):
    var timeout: Opt[
        SpanSec,
        parse=_parse_span_sec,
        type_name="duration",
        validate=_check_max_span,
    ]
    var grace: Opt[
        SpanSec,
        parse=_parse_span_sec,
        type_name="duration",
        default = Optional[SpanSec](SpanSec(30)),
        validate=_check_max_span,
    ]

    def __init__(out self):
        self.timeout = Opt[
            SpanSec,
            parse=_parse_span_sec,
            type_name="duration",
            validate=_check_max_span,
        ]()
        self.grace = Opt[
            SpanSec,
            parse=_parse_span_sec,
            type_name="duration",
            default = Optional[SpanSec](SpanSec(30)),
            validate=_check_max_span,
        ]()

    @staticmethod
    def clic_command() -> Command:
        return Command(name="mpr21", interactive=True)


def test_mojo_custom_leaf_parser() raises:
    # 1. Custom leaf parsing via CLI + default fallback.
    var ok_args: List[String] = ["--timeout", "2m"]
    var ok_res = clic.parse_from[CustomParserMojoApp](ok_args)
    assert_true(ok_res.is_run())
    assert_equal(ok_res.value().timeout.value.secs, 120)
    assert_equal(ok_res.value().grace.value.secs, 30)

    # 2. Invalid input produces a `deserialize` error with provenance.
    var bad_args: List[String] = ["--timeout", "10x"]
    var bad_res = clic.parse_from[CustomParserMojoApp](bad_args)
    assert_true(bad_res.is_err())
    assert_equal(bad_res.err.kind, "deserialize")
    assert_true("expected `<n>s` or `<n>m`" in bad_res.err.message)

    # 3. Combined `parse` + `validate` runs in both `parse_from` and direct `check`.
    var over_args: List[String] = ["--timeout", "120m"]
    var over_res = clic.parse_from[CustomParserMojoApp](over_args)
    assert_true(over_res.is_err())
    assert_equal(over_res.err.kind, "validation")
    assert_true("exceed 1h" in over_res.err.message)

    var bad_direct = CustomParserMojoApp()
    bad_direct.timeout.value = SpanSec(7200)
    var check_err = clic.check(bad_direct)
    assert_true(Bool(check_err))
    assert_equal(check_err.value().kind, "validation")
    assert_true("exceed 1h" in check_err.value().message)

    # 4. Interactive re-prompting invokes the custom leaf parser.
    var mocks: List[String] = ["bad", "45s"]
    var prompted = clic.parse_from[CustomParserMojoApp](
        List[String](), mock_prompts=mocks^
    )
    assert_true(prompted.is_run())
    assert_equal(prompted.value().timeout.value.secs, 45)
    assert_equal(prompted.value().grace.value.secs, 30)


struct Pr22Range(Copyable, Defaultable, Deinitable, clic.ClicValidate):
    var lo: clic.Opt[UInt16, default = Optional[UInt16](1)]
    var hi: clic.Opt[UInt16, default = Optional[UInt16](10)]

    def __init__(out self):
        self.lo = clic.Opt[UInt16, default = Optional[UInt16](1)]()
        self.hi = clic.Opt[UInt16, default = Optional[UInt16](10)]()

    def validate(self) raises:
        if self.lo.value > self.hi.value:
            raise Error("lo must be <= hi")


struct Pr22Flat(Copyable, Defaultable, Deinitable, clic.ClicValidate):
    var min_w: clic.Opt[UInt16, default = Optional[UInt16](1)]
    var max_w: clic.Opt[UInt16, default = Optional[UInt16](4)]

    def __init__(out self):
        self.min_w = clic.Opt[UInt16, default = Optional[UInt16](1)]()
        self.max_w = clic.Opt[UInt16, default = Optional[UInt16](4)]()

    def validate(self) raises:
        if self.min_w.value > self.max_w.value:
            raise Error("min_w must be <= max_w")


struct Pr22OldServe(
    Copyable, Defaultable, Deinitable, clic.ClicSubcommand, clic.ClicValidate
):
    var workers: clic.Opt[UInt16, default = Optional[UInt16](2)]

    def __init__(out self):
        self.workers = clic.Opt[UInt16, default = Optional[UInt16](2)]()

    @staticmethod
    def clic_subcommand() -> clic.SubcommandInfo:
        return clic.SubcommandInfo(name="old-serve", deprecated="use serve")

    def validate(self) raises:
        if self.workers.value == 13:
            raise Error("unlucky worker count")


struct Pr22Fast(Copyable, Defaultable, Deinitable):
    def __init__(out self):
        pass


struct Pr22LegacyMode(
    Copyable, Defaultable, Deinitable, clic.ClicVariant, clic.ClicValidate
):
    var value: UInt16

    def __init__(out self):
        self.value = 1

    @staticmethod
    def clic_variant() -> clic.VariantInfo:
        return clic.VariantInfo(
            name="legacy-mode", newtype=True, deprecated="use fast"
        )

    def validate(self) raises:
        if self.value == 0:
            raise Error("legacy-mode value must be > 0")


struct Pr22App(
    Copyable, Defaultable, Deinitable, clic.ClicCommand, clic.ClicValidate
):
    var port: clic.Opt[UInt16, default = Optional[UInt16](8080)]
    var old_host: clic.Opt[Optional[String], deprecated="use --port"]
    var range: Pr22Range
    var flat: clic.Flatten[Pr22Flat]
    var mode: clic.Opt[
        clic.ValueEnum[Pr22Fast, Pr22LegacyMode], default_empty=True
    ]
    var cmd: clic.Subcommand[Pr22OldServe, required=False]

    def __init__(out self):
        self.port = clic.Opt[UInt16, default = Optional[UInt16](8080)]()
        self.old_host = clic.Opt[Optional[String], deprecated="use --port"]()
        self.range = Pr22Range()
        self.flat = clic.Flatten[Pr22Flat]()
        self.mode = clic.Opt[
            clic.ValueEnum[Pr22Fast, Pr22LegacyMode], default_empty=True
        ]()
        self.cmd = clic.Subcommand[Pr22OldServe, required=False]()

    @staticmethod
    def clic_command() -> clic.Command:
        var remaps = List[clic.Remap]()
        remaps.append(
            clic.Remap(
                "port",
                "legacy-port",
                hidden=True,
                deprecated="use --port",
            )
        )
        return clic.Command(name="mojopr22", remaps=remaps)

    def validate(self) raises:
        if self.port.value == 9999 and self.cmd.is_a[Pr22OldServe]():
            raise Error("port 9999 forbidden with old-serve")


def test_mojo_container_validators_deprecations_and_hidden_remaps() raises:
    # 1. Clean defaults emit zero warnings.
    var clean = clic.parse_from[Pr22App](List[String]())
    assert_true(clean.is_run())
    assert_equal(len(clean.warnings), 0)

    # 2. `--help` omits hidden remap and shows deprecation annotations.
    var help_args: List[String] = ["--help"]
    var help_out = clic.parse_from[Pr22App](help_args)
    assert_true(help_out.is_exit())
    assert_false("legacy-port" in help_out.stdout)
    assert_true("deprecated: use --port" in help_out.stdout)
    assert_true("deprecated: use serve" in help_out.stdout)

    # 3. Hidden deprecated remap + deprecated field/variant/subcommand emit `deprecated` warnings.
    var dep_args: List[String] = [
        "--legacy-port=4040",
        "--old-host=h",
        "--mode={ legacy-mode = 5 }",
        "old-serve",
    ]
    var dep = clic.parse_from[Pr22App](dep_args)
    assert_true(dep.is_run())
    assert_equal(dep.value().port.value, 4040)
    assert_equal(len(dep.warnings), 4)
    for i in range(len(dep.warnings)):
        assert_equal(dep.warnings[i].kind, "deprecated")

    # 4. Container validators run on root (with active subcommand), nested, flat, subcommand, and variant.
    var bad_args: List[String] = [
        "--range.lo=20",
        "--range.hi=5",
        "--min-w=8",
        "--max-w=2",
        "--mode={ legacy-mode = 0 }",
    ]
    var bad = clic.parse_from[Pr22App](bad_args)
    assert_true(bad.is_err())
    assert_equal(bad.err.kind, "validation")
    assert_true("lo must be <= hi" in bad.err.message)
    assert_true("min_w must be <= max_w" in bad.err.message)
    assert_true("legacy-mode value must be > 0" in bad.err.message)

    var bad_root_args: List[String] = ["--port=9999", "old-serve"]
    var bad_root = clic.parse_from[Pr22App](bad_root_args)
    assert_true(bad_root.is_err())
    assert_true("port 9999 forbidden with old-serve" in bad_root.err.message)

    var bad_sub_args: List[String] = ["old-serve", "--workers=13"]
    var bad_sub = clic.parse_from[Pr22App](bad_sub_args)
    assert_true(bad_sub.is_err())
    assert_true("unlucky worker count" in bad_sub.err.message)

    # 5. Direct `check` invokes all container validators cleanly.
    var direct = Pr22App()
    direct.port.value = 9999
    direct.range.lo.value = 9
    direct.range.hi.value = 1
    direct.flat.value.min_w.value = 7
    direct.flat.value.max_w.value = 2
    var lm = Pr22LegacyMode()
    lm.value = 0
    direct.mode.value = clic.ValueEnum[Pr22Fast, Pr22LegacyMode].of(lm^)
    var os = Pr22OldServe()
    os.workers.value = 13
    direct.cmd = clic.Subcommand[Pr22OldServe, required=False].of(os^)
    var cerr = clic.check(direct)
    assert_true(Bool(cerr))
    assert_equal(cerr.value().kind, "validation")
    assert_true("port 9999 forbidden with old-serve" in cerr.value().message)
    assert_true("lo must be <= hi" in cerr.value().message)
    assert_true("min_w must be <= max_w" in cerr.value().message)
    assert_true("legacy-mode value must be > 0" in cerr.value().message)
    assert_true("unlucky worker count" in cerr.value().message)


struct Pr23Serve(Copyable, Defaultable, Deinitable):
    var port: clic.Opt[UInt16, default = Optional[UInt16](8080)]

    def __init__(out self):
        self.port = clic.Opt[UInt16, default = Optional[UInt16](8080)]()


struct Pr23App(clic.ClicCommand, Copyable, Defaultable, Deinitable):
    var name: clic.Opt[String, default = Optional[String]("demo")]
    var token: clic.Opt[clic.Secret[String], prompt=True, prompt_label="API Token"]
    var cmd: clic.Subcommand[Pr23Serve, required=True]

    def __init__(out self):
        self.name = clic.Opt[String, default = Optional[String]("demo")]()
        self.token = clic.Opt[
            clic.Secret[String], prompt=True, prompt_label="API Token"
        ]()
        self.cmd = clic.Subcommand[Pr23Serve, required=True]()

    @staticmethod
    def clic_command() -> clic.Command:
        return clic.Command(name="mojopr23", interactive=True)


def _pr23_structured_prompt(
    mut log: List[String], req: clic.PromptRequest
) raises -> Optional[String]:
    var path_str = String()
    for i in range(len(req.path)):
        if i > 0:
            path_str += "."
        path_str += req.path[i]
    log.append(
        path_str
        + "|"
        + req.label
        + "|"
        + req.kind
        + "|"
        + ("1" if req.secret else "0")
        + "|"
        + String(len(req.choices))
    )
    if path_str == "token":
        return Optional[String]("mojo-secret-ans")
    if path_str == "":
        return Optional[String]("pr23-serve")
    return Optional[String]("")


def _pr23_kv_parse(text: String, name: String) raises -> String:
    return '{"name":"from-kv"}'


def _pr23_kv_serialize(table_json: String) raises -> String:
    return "serialized=" + table_json + "\n"


def test_mojo_structured_prompter_yaml_render_and_custom_format_serialize() raises:
    # 1. Structured `PromptRequest` flows to `PrompterSpec.with_state(seen, prompt=...)`.
    var seen = ArcPointer(List[String]())
    var pspec = clic.PrompterSpec.with_state(
        seen,
        prompt=_pr23_structured_prompt,
    )
    var res = clic.parse_from[Pr23App](
        List[String](),
        options=clic.ParseOptions().with_prompter(pspec^),
    )
    assert_true(res.is_run())
    assert_equal(res.value().token.value.expose(), "mojo-secret-ans")
    assert_true(res.value().cmd.is_a[Pr23Serve]())
    assert_equal(len(seen[]), 2)
    assert_equal(seen[][0], "token|API Token|secret|1|0")
    assert_equal(seen[][1], "|Command|choice|0|1")

    # 2. Custom `FormatSpec` with `serialize_fn` works on `--print-config kv` and `--print-default-config=kv`.
    var kv_exts: List[String] = ["kv"]
    var kv_fmt = clic.FormatSpec(kv_exts^, _pr23_kv_parse, _pr23_kv_serialize)
    var ro_exts: List[String] = ["ro"]
    var ro_fmt = clic.FormatSpec(ro_exts^, _pr23_kv_parse)

    var env = Dict[String, String]()
    env["MOJOPR23_TOKEN"] = "MOJO_SER_CANARY"
    var kv_args: List[String] = ["--print-config", "kv", "pr23-serve"]
    var kv_out = clic.parse_from[Pr23App](
        kv_args,
        env,
        options=clic.ParseOptions().with_format(kv_fmt^),
    )
    assert_true(kv_out.is_exit())
    assert_true("serialized=" in kv_out.stdout)
    assert_true("<redacted>" in kv_out.stdout)
    assert_false("MOJO_SER_CANARY" in kv_out.stdout)

    var ro_args: List[String] = ["--print-default-config=ro"]
    var ro_out = clic.parse_from[Pr23App](
        ro_args,
        options=clic.ParseOptions().with_format(ro_fmt^),
    )
    assert_true(ro_out.is_err())
    assert_true("does not support serialization" in ro_out.err.message)

    # 3. YAML `--print-config` & `--print-default-config`.
    var y_args: List[String] = [
        "--name",
        "yes",
        "--print-config",
        "yaml",
        "pr23-serve",
        "--port",
        "9090",
    ]
    var y_out = clic.parse_from[Pr23App](y_args, env)
    assert_true(y_out.is_exit())
    assert_true('name: "yes"' in y_out.stdout)
    assert_true('token: "<redacted>"' in y_out.stdout)
    assert_false("MOJO_SER_CANARY" in y_out.stdout)
    assert_true("port: 9090" in y_out.stdout)

    var yd_args: List[String] = ["--print-default-config=yml"]
    var yd_out = clic.parse_from[Pr23App](yd_args)
    assert_true(yd_out.is_exit())
    assert_true("# Default configuration template for mojopr23" in yd_out.stdout)


struct Pr31Serve(clic.ClicSubcommand, Copyable, Defaultable, Deinitable):
    var port: clic.Opt[UInt16, short="p", default = Optional[UInt16](8080)]

    def __init__(out self):
        self.port = clic.Opt[
            UInt16, short="p", default = Optional[UInt16](8080)
        ]()

    @staticmethod
    def clic_subcommand() -> clic.SubcommandInfo:
        var aliases: List[String] = ["s", "srv"]
        var hidden: List[String] = ["old-s"]
        return clic.SubcommandInfo(
            name="serve",
            aliases=aliases,
            hidden_aliases=hidden,
            default=True,
        )


struct Pr31Run(clic.ClicSubcommand, Copyable, Defaultable, Deinitable):
    var files: clic.Opt[clic.Seq[String], positional=True, default_empty=True]
    var extra: clic.Opt[
        clic.Seq[String], positional=True, last=True, default_empty=True
    ]

    def __init__(out self):
        self.files = clic.Opt[
            clic.Seq[String], positional=True, default_empty=True
        ]()
        self.extra = clic.Opt[
            clic.Seq[String], positional=True, last=True, default_empty=True
        ]()

    @staticmethod
    def clic_subcommand() -> clic.SubcommandInfo:
        return clic.SubcommandInfo(name="run")


struct Pr31Exec(clic.ClicSubcommand, Copyable, Defaultable, Deinitable):
    var argv: clic.Opt[
        clic.Seq[String], positional=True, trailing=True, default_empty=True
    ]

    def __init__(out self):
        self.argv = clic.Opt[
            clic.Seq[String], positional=True, trailing=True, default_empty=True
        ]()

    @staticmethod
    def clic_subcommand() -> clic.SubcommandInfo:
        return clic.SubcommandInfo(name="exec")


struct Pr31External(clic.ClicSubcommand, Copyable, Defaultable, Deinitable):
    var args: clic.Opt[clic.Seq[String], default_empty=True]

    def __init__(out self):
        self.args = clic.Opt[clic.Seq[String], default_empty=True]()

    @staticmethod
    def clic_subcommand() -> clic.SubcommandInfo:
        return clic.SubcommandInfo(name="external", external=True)


struct Pr31App(clic.ClicCommand, Copyable, Defaultable, Deinitable):
    var color_mode: clic.Opt[
        clic.Maybe[String],
        short="C",
        default_missing_value = Optional[String]("always"),
    ]
    var headers: clic.Opt[clic.Map[String], short="H", default_empty=True]
    var tags: clic.Opt[clic.Seq[String], delimiter=",", default_empty=True]
    var cmd: clic.Subcommand[
        Pr31Serve, Pr31Run, Pr31Exec, Pr31External, required=True
    ]

    def __init__(out self):
        self.color_mode = clic.Opt[
            clic.Maybe[String],
            short="C",
            default_missing_value = Optional[String]("always"),
        ]()
        self.headers = clic.Opt[
            clic.Map[String], short="H", default_empty=True
        ]()
        self.tags = clic.Opt[
            clic.Seq[String], delimiter=",", default_empty=True
        ]()
        self.cmd = clic.Subcommand[
            Pr31Serve, Pr31Run, Pr31Exec, Pr31External, required=True
        ]()

    @staticmethod
    def clic_command() -> clic.Command:
        return clic.Command(name="mojopr31")


def test_mojo_subcommand_aliases_default_external_and_cli_grammar_extensions() raises:
    var env = Dict[String, String]()
    env["MOJOPR31_SERVE__PORT"] = "7272"
    var args1: List[String] = [
        "--color-mode",
        "-H",
        "A=1",
        "-H",
        "B=2",
        "--tags",
        "x,y",
        "--tags",
        "z",
    ]
    var r1 = clic.parse_from[Pr31App](args1, env)
    assert_true(r1.is_run())
    assert_equal(r1.value().color_mode.value.value(), "always")
    assert_equal(r1.value().headers.value.get("A"), "1")
    assert_equal(r1.value().headers.value.get("B"), "2")
    assert_equal(len(r1.value().tags.value), 3)
    assert_equal(r1.value().tags.value.items[0], "x")
    assert_equal(r1.value().tags.value.items[2], "z")
    assert_true(r1.value().cmd.is_a[Pr31Serve]())
    assert_equal(r1.value().cmd.get[Pr31Serve]().port.value, 7272)

    var alias_args: List[String] = ["old-s", "-p", "9005"]
    var r_alias = clic.parse_from[Pr31App](alias_args)
    assert_true(r_alias.is_run())
    assert_true(r_alias.value().cmd.is_a[Pr31Serve]())
    assert_equal(r_alias.value().cmd.get[Pr31Serve]().port.value, 9005)

    var last_args: List[String] = ["run", "a.mojo", "--", "--nocapture", "-v"]
    var r_last = clic.parse_from[Pr31App](last_args)
    assert_true(r_last.is_run())
    assert_true(r_last.value().cmd.is_a[Pr31Run]())
    var run_sub = r_last.value().cmd.get[Pr31Run]()
    assert_equal(len(run_sub.files.value), 1)
    assert_equal(len(run_sub.extra.value), 2)
    assert_equal(run_sub.extra.value.items[0], "--nocapture")

    var trail_args: List[String] = ["exec", "echo", "--help", "-H", "raw"]
    var r_trail = clic.parse_from[Pr31App](trail_args)
    assert_true(r_trail.is_run())
    assert_true(r_trail.value().cmd.is_a[Pr31Exec]())
    var exec_sub = r_trail.value().cmd.get[Pr31Exec]()
    assert_equal(len(exec_sub.argv.value), 4)
    assert_equal(exec_sub.argv.value.items[1], "--help")

    var ext_args: List[String] = ["plugin-z", "--help", "--x=1"]
    var r_ext = clic.parse_from[Pr31App](ext_args)
    assert_true(r_ext.is_run())
    assert_true(r_ext.value().cmd.is_a[Pr31External]())
    var ext_sub = r_ext.value().cmd.get[Pr31External]()
    assert_equal(len(ext_sub.args.value), 3)
    assert_equal(ext_sub.args.value.items[0], "plugin-z")


struct Pr32App(clic.ClicCommand, Copyable, Defaultable, Deinitable):
    var host: clic.Opt[String, default="def-host"]
    var port: clic.Opt[UInt16, default=UInt16(8080)]
    var layer: clic.Opt[String, default="def-layer"]
    var token: clic.Opt[
        String,
        env="MOJO_NEW_TOK,MOJO_OLD_TOK,MOJOPR32_LEGACY_TOK",
        default="none",
    ]

    def __init__(out self):
        self.host = clic.Opt[String, default="def-host"]()
        self.port = clic.Opt[UInt16, default=UInt16(8080)]()
        self.layer = clic.Opt[String, default="def-layer"]()
        self.token = clic.Opt[
            String,
            env="MOJO_NEW_TOK,MOJO_OLD_TOK,MOJOPR32_LEGACY_TOK",
            default="none",
        ]()

    @staticmethod
    def clic_command() -> clic.Command:
        var stops: List[String] = [".git"]
        var names: List[String] = [".mojopr32rc", "mojopr32"]
        return clic.Command(
            name="mojopr32",
            discover=clic.Discover(walk_up=True, local=True, stop_at=stops^),
            config_names=names^,
        )


def test_mojo_config_layers_stdin_discovery_and_env_fallbacks() raises:
    var tmp = _make_temp_dir("pr32")
    try:
        var outer = tmp / "outer"
        var repo = outer / "repo"
        var sub = repo / "sub"
        makedirs(sub, exist_ok=True)
        makedirs(repo / ".git", exist_ok=True)
        (outer / ".mojopr32rc.toml").write_text('host = "outer-ignored"\n')
        (repo / ".mojopr32rc.toml").write_text(
            'host = "repo-host"\nport = 7001\n'
        )
        var extless = sub / ".myrc"
        extless.write_text('{"layer": "extless-json"}')

        var opts = (
            clic.ParseOptions()
            .with_cwd(String(sub))
            .with_default_format("json")
            .with_base_config_str("toml", 'host = "base-preset"\n')
            .with_optional_config_file(String(sub / "missing.toml"))
            .with_config_str("json", '{"port": 7002}')
            .with_stdin('{"port": 7777}')
        )
        var args1: List[String] = ["-c", String(extless), "-c", "-"]
        var env1 = Dict[String, String]()
        env1["MOJO_OLD_TOK"] = "fallback-ok"
        env1["MOJOPR32_LEGACY_TOK"] = "lower"
        var r1 = clic.parse_from[Pr32App](args1, env1, options=opts)
        assert_true(r1.is_run())
        assert_equal(r1.value().host.value, "repo-host")
        assert_equal(r1.value().port.value, UInt16(7777))
        assert_equal(r1.value().layer.value, "extless-json")
        assert_equal(r1.value().token.value, "fallback-ok")
        assert_equal(len(r1.warnings), 0)

        var env2 = Dict[String, String]()
        env2["MOJO_NEW_TOK"] = "primary-ok"
        env2["MOJO_OLD_TOK"] = "fallback-ok"
        var r2 = clic.parse_from[Pr32App](
            List[String](), env2, cwd=String(sub)
        )
        assert_true(r2.is_run())
        assert_equal(r2.value().token.value, "primary-ok")

        var args3: List[String] = ["-c", "toml:-"]
        var r3 = clic.parse_from[Pr32App](
            args3,
            options=clic.ParseOptions()
            .with_cwd(String(sub))
            .with_default_format("json")
            .with_stdin("port = 9191\n"),
        )
        assert_true(r3.is_run())
        assert_equal(r3.value().port.value, UInt16(9191))
    finally:
        _cleanup(tmp)


struct Pr33Tls(Copyable, Defaultable, Deinitable):
    var cert: clic.Maybe[String]
    var key: clic.Maybe[String]

    def __init__(out self):
        self.cert = clic.Maybe[String]()
        self.key = clic.Maybe[String]()


struct Pr33App(clic.ClicCommand, Copyable, Defaultable, Deinitable):
    var workers: clic.Opt[UInt16, gt=0, lt=64, default=UInt16(4)]
    var ratio: clic.Opt[Float64, gt_float=0.0, lt_float=1.0, default=0.5]
    var label: clic.Opt[String, min_len=2, max_len=4, default="ok"]
    var tags: clic.Opt[
        clic.Seq[String], min_len=1, max_len=3, unique=True, default_empty=True
    ]
    var port: clic.Opt[UInt16, requires="tls.key", default=UInt16(8080)]
    var unix_socket: clic.Opt[
        clic.Maybe[String], conflicts_with="port,tls.cert"
    ]
    var tls: Pr33Tls

    def __init__(out self):
        self.workers = clic.Opt[UInt16, gt=0, lt=64, default=UInt16(4)]()
        self.ratio = clic.Opt[
            Float64, gt_float=0.0, lt_float=1.0, default=0.5
        ]()
        self.label = clic.Opt[String, min_len=2, max_len=4, default="ok"]()
        self.tags = clic.Opt[
            clic.Seq[String],
            min_len=1,
            max_len=3,
            unique=True,
            default_empty=True,
        ]()
        self.port = clic.Opt[
            UInt16, requires="tls.key", default=UInt16(8080)
        ]()
        self.unix_socket = clic.Opt[
            clic.Maybe[String], conflicts_with="port,tls.cert"
        ]()
        self.tls = Pr33Tls()

    @staticmethod
    def clic_command() -> clic.Command:
        return clic.Command(name="mojopr33")


def test_mojo_constraints_len_gt_lt_unique_and_dotted_defaulted_relations() raises:
    var ok_args: List[String] = [
        "--unix-socket",
        "/tmp/s",
        "--tags",
        "a",
        "--tags",
        "b",
    ]
    var r_ok = clic.parse_from[Pr33App](ok_args)
    assert_true(r_ok.is_run())
    assert_equal(r_ok.value().port.value, UInt16(8080))
    assert_equal(len(r_ok.value().tags.value), 2)

    var bad_args: List[String] = [
        "--workers",
        "0",
        "--ratio",
        "1.0",
        "--label",
        "a",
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
    var r_bad = clic.parse_from[Pr33App](bad_args)
    assert_true(r_bad.is_err())
    assert_true("greater than 0" in r_bad.err.message)
    assert_true("less than 1" in r_bad.err.message)
    assert_true("length 1 must be at least 2" in r_bad.err.message)
    assert_true("duplicate item in list" in r_bad.err.message)
    assert_true("requires `tls.key`" in r_bad.err.message)
    assert_true("cannot be used together with `port`" in r_bad.err.message)
    assert_true("cannot be used together with `tls.cert`" in r_bad.err.message)

    var help_args: List[String] = ["--help"]
    var r_help = clic.parse_from[Pr33App](help_args)
    assert_true(r_help.is_exit())
    assert_true("requires: --tls.key" in r_help.stdout)
    assert_true("conflicts with: --port, --tls.cert" in r_help.stdout)
    assert_true("unique" in r_help.stdout)


struct Pr41Serve(clic.ClicSubcommand, Copyable, Defaultable, Deinitable):
    var port: clic.Opt[
        UInt16, short="p", value_name="PORT", default=UInt16(8080)
    ]
    var target: clic.Opt[
        String,
        positional=True,
        cli_only=True,
        value_name="FILE",
        value_hint="path",
    ]

    def __init__(out self):
        self.port = clic.Opt[
            UInt16, short="p", value_name="PORT", default=UInt16(8080)
        ]()
        self.target = clic.Opt[
            String,
            positional=True,
            cli_only=True,
            value_name="FILE",
            value_hint="path",
        ]()

    @staticmethod
    def clic_subcommand() -> clic.SubcommandInfo:
        return clic.SubcommandInfo(
            name="serve",
            about="Start server.\n\nRuns until stopped.",
            before_help="Mojo serve before.",
            after_help="Mojo serve after.",
        )


struct Pr41Hidden(clic.ClicSubcommand, Copyable, Defaultable, Deinitable):
    var ok: Bool

    def __init__(out self):
        self.ok = False

    @staticmethod
    def clic_subcommand() -> clic.SubcommandInfo:
        return clic.SubcommandInfo(name="internal", hidden=True)


struct Pr41App(clic.ClicCommand, Copyable, Defaultable, Deinitable):
    var host: clic.Opt[
        String,
        doc="Bind host\n\nSecond host line.",
        help_heading="Network",
        value_name="HOST",
        value_hint="hostname",
        default="localhost",
    ]
    var cmd: clic.Subcommand[Pr41Serve, Pr41Hidden]

    def __init__(out self):
        self.host = clic.Opt[
            String,
            doc="Bind host\n\nSecond host line.",
            help_heading="Network",
            value_name="HOST",
            value_hint="hostname",
            default="localhost",
        ]()
        self.cmd = clic.Subcommand[Pr41Serve, Pr41Hidden]()

    @staticmethod
    def clic_command() -> clic.Command:
        return clic.Command(
            name="mojopr41",
            version="1.0.0",
            about="Root line.\n\nDetailed root paragraph.",
            before_help="Mojo before.",
            after_help="Mojo after.",
        )


def test_mojo_help_formatting_diff_config_scoped_default_and_schema() raises:
    var short_args: List[String] = ["-h"]
    var h_short = clic.parse_from[Pr41App](short_args)
    assert_true(h_short.is_exit())
    assert_true("Mojo before." in h_short.stdout)
    assert_true("Network:" in h_short.stdout)
    assert_true("--host <HOST>" in h_short.stdout)
    assert_false("Detailed root paragraph." in h_short.stdout)
    assert_false("internal" in h_short.stdout)

    var verb_args: List[String] = ["help", "serve"]
    var h_verb = clic.parse_from[Pr41App](verb_args)
    assert_true(h_verb.is_exit())
    assert_true("Mojo serve before." in h_verb.stdout)
    assert_true("Runs until stopped." in h_verb.stdout)
    assert_true("<FILE>" in h_verb.stdout)
    assert_true("Mojo serve after." in h_verb.stdout)

    var pc_args: List[String] = ["--print-config", "serve", "--port", "9090"]
    var pc = clic.parse_from[Pr41App](pc_args)
    assert_true(pc.is_exit())
    assert_true("port = 9090" in pc.stdout)

    var diff_args: List[String] = [
        "--print-config-diff=json",
        "serve",
        "--port",
        "9090",
    ]
    var diff = clic.parse_from[Pr41App](diff_args)
    assert_true(diff.is_exit())
    assert_true("9090" in diff.stdout)
    assert_false("localhost" in diff.stdout)

    var sub_def_args: List[String] = ["serve", "--print-default-config"]
    var sub_def = clic.parse_from[Pr41App](sub_def_args)
    assert_true(sub_def.is_exit())
    assert_true("[serve]" in sub_def.stdout)
    assert_false("localhost" in sub_def.stdout)

    var sch_args: List[String] = ["--print-schema"]
    var sch = clic.parse_from[Pr41App](sch_args)
    assert_true(sch.is_exit())
    assert_true("https://json-schema.org/draft/2020-12/schema" in sch.stdout)
    assert_false("internal" in sch.stdout)

    var zsh_args: List[String] = ["--completions", "zsh"]
    var zsh = clic.parse_from[Pr41App](zsh_args)
    assert_true(zsh.is_exit())
    assert_false("COMPREPLY" in zsh.stdout)
    assert_true("_hosts" in zsh.stdout)


struct Pr42None(Copyable, Defaultable, Deinitable):
    def __init__(out self):
        pass


struct Pr42Basic(Copyable, Defaultable, Deinitable):
    var user: String
    var pass_word: clic.Opt[
        clic.Secret[String], prompt=True, prompt_label="Basic Pass", prompt_confirm=True
    ]

    def __init__(out self):
        self.user = String()
        self.pass_word = clic.Opt[
            clic.Secret[String],
            prompt=True,
            prompt_label="Basic Pass",
            prompt_confirm=True,
        ]()


struct Pr42App(clic.ClicCommand, Copyable, Defaultable, Deinitable):
    var token: clic.Opt[
        clic.Secret[String],
        secret_file=True,
        prompt=True,
        prompt_label="API Token",
        prompt_confirm=True,
    ]
    var auth: clic.ValueEnum[Pr42None, Pr42Basic]
    var endpoint: clic.Tup[String, UInt16]
    var port: clic.Opt[UInt16, prompt=True, default=UInt16(8080)]

    def __init__(out self):
        self.token = clic.Opt[
            clic.Secret[String],
            secret_file=True,
            prompt=True,
            prompt_label="API Token",
            prompt_confirm=True,
        ]()
        self.auth = clic.ValueEnum[Pr42None, Pr42Basic]()
        self.endpoint = clic.Tup[String, UInt16]()
        self.port = clic.Opt[UInt16, prompt=True, default=UInt16(8080)]()

    @staticmethod
    def clic_command() -> clic.Command:
        return clic.Command(name="mojopr42", interactive=True)


def test_mojo_secret_file_and_interactive_prompting_completeness() raises:
    var tok_path = "/tmp/clic_mojo_pr42_tok.txt"
    with open(tok_path, "w") as f:
        f.write("mojo-file-tok\n")

    # 1. `--token-file` without `allow_cli`, env `*_FILE`, and direct+file conflict.
    var cli_args: List[String] = [
        "--token-file",
        tok_path,
        "--auth",
        "pr42-none",
        "--endpoint",
        '["h", 80]',
        "--port",
        "8080",
    ]
    var cli_res = clic.parse_from[Pr42App](cli_args)
    assert_true(cli_res.is_run())
    assert_equal(cli_res.value().token.value.expose(), "mojo-file-tok")

    var env_args: List[String] = [
        "--auth",
        "pr42-none",
        "--endpoint",
        '["h", 80]',
        "--port",
        "8080",
    ]
    var env_vars = Dict[String, String]()
    env_vars["MOJOPR42_TOKEN_FILE"] = tok_path
    var env_res = clic.parse_from[Pr42App](env_args, env=env_vars)
    assert_true(env_res.is_run())
    assert_equal(env_res.value().token.value.expose(), "mojo-file-tok")

    var conflict_env = Dict[String, String]()
    conflict_env["MOJOPR42_TOKEN"] = "direct"
    conflict_env["MOJOPR42_TOKEN_FILE"] = tok_path
    var conflict_res = clic.parse_from[Pr42App](env_args, env=conflict_env)
    assert_true(conflict_res.is_err())
    assert_equal(conflict_res.err.kind, "usage")

    # 2. Interactive prompting: confirm mismatch + retry, payload enum, tuple, defaulted prompt.
    var mocks: List[String] = [
        "bad1",
        "bad2",
        "tok-ok",
        "tok-ok",
        "pr42-basic",
        "alice",
        "sub-pw",
        "sub-pw",
        "svc.local",
        "9000",
        "",
    ]
    var prompted = clic.parse_from[Pr42App](List[String](), mock_prompts=mocks^)
    assert_true(prompted.is_run())
    assert_equal(prompted.value().token.value.expose(), "tok-ok")
    assert_true(prompted.value().auth.is_a[Pr42Basic]())
    var basic = prompted.value().auth.get[Pr42Basic]()
    assert_equal(basic.user, "alice")
    assert_equal(basic.pass_word.value.expose(), "sub-pw")
    assert_equal(prompted.value().endpoint.values[0], "svc.local")
    assert_equal(prompted.value().endpoint.values[1], UInt16(9000))
    assert_equal(prompted.value().port.value, UInt16(8080))

    # 3. `"<redacted>"` round-trip re-prompting.
    var opts = clic.ParseOptions().with_config_str(
        "toml",
        'token = "<redacted>"\nauth = "pr42-none"\nendpoint = ["h", 443]\nport = 8081\n',
    )
    var rt_mocks: List[String] = ["reloaded-tok", "reloaded-tok"]
    var rt = clic.parse_from[Pr42App](
        List[String](), options=opts, mock_prompts=rt_mocks^
    )
    assert_true(rt.is_run())
    assert_equal(rt.value().token.value.expose(), "reloaded-tok")
    assert_equal(rt.value().port.value, UInt16(8081))

    # 4. Help advertises `--token-file` and `MOJOPR42_TOKEN_FILE`.
    var help_args: List[String] = ["--help"]
    var help_out = clic.parse_from[Pr42App](help_args)
    assert_true(help_out.is_exit())
    assert_true("--token-file <file>" in help_out.stdout)
    assert_true("MOJOPR42_TOKEN_FILE" in help_out.stdout)


# ---------------------------------------------------------------------------
# 22. Generic container reflection, 128-bit ints, std.pathlib.Path,
#     wrapper ergonomics, non-Defaultable Outcome, and typed ClicError
# ---------------------------------------------------------------------------


struct NonDefaultVal(Copyable, Deinitable):
    var x: Int

    def __init__(out self, x: Int):
        self.x = x


@fieldwise_init
struct Pr44GenericApp(ClicCommand, Copyable, Defaultable, Deinitable):
    var count_u: Opt[UInt, default = Optional[UInt](UInt(7))]
    var signed128: Opt[
        Int128,
        min_i128 = Optional[Int128](Int128(-1000000000000000000000000)),
        default = Optional[Int128](Int128(0)),
    ]
    var big_u128: Opt[
        UInt128,
        min_u128 = Optional[UInt128](
            UInt128(170141183460469231731687303715884105728)
        ),
        default = Optional[UInt128](
            UInt128(170141183460469231731687303715884105729)
        ),
    ]
    var resolved: Path
    var literal: Opt[OsPath, doc="Literal non-resolved path"]
    var opt_route: Optional[Route]
    var opt_secret: Optional[Secret[String]]
    var opt_u32: Optional[UInt32]
    var routes: Opt[List[Route], default_empty=True]
    var tags: Opt[Set[String], delimiter=",", default_empty=True]
    var ports: Opt[Dict[String, UInt16], default_empty=True]
    var paths: Opt[List[OsPath], default_empty=True]

    @staticmethod
    def clic_command() -> Command:
        return Command(name="mojopr44a")


def test_mojo_generic_containers_128bit_paths_and_ergonomics() raises:
    var tmp = _make_temp_dir("pr44a")
    try:
        var nested = tmp / "nested"
        makedirs(nested, exist_ok=True)
        var cfg = nested / "app.toml"
        cfg.write_text(
            'resolved = "data/in.txt"\n'
            + 'literal = "data/in.txt"\n'
            + 'opt_secret = "hidden-opt"\n'
            + 'opt_u32 = 42000\n'
            + 'paths = ["a/b.txt"]\n'
            + "[opt_route]\n"
            + 'target = "10.0.0.1:80"\n'
            + "tls = true\n"
            + "[ports]\n"
            + "http = 80\n"
            + "https = 443\n"
        )

        var args: List[String] = [
            "--config",
            String(cfg),
            "--count-u",
            "99",
            "--signed128",
            "-999999999999999999999999",
            "--big-u128",
            "340282366920938463463374607431768211455",
            "--tags",
            "alpha,beta,alpha",
        ]
        var res = clic.parse_from[Pr44GenericApp](args)
        assert_true(res.is_run())
        ref v = res.unwrap_ref()
        assert_equal(v.count_u.value, UInt(99))
        assert_equal(v.signed128.value, Int128(-999999999999999999999999))
        assert_equal(
            v.big_u128.value,
            UInt128(340282366920938463463374607431768211455),
        )
        # `clic.Path` resolves relative to config dir; `std.pathlib.Path` stays literal.
        assert_equal(v.resolved.as_os_path(), nested / "data" / "in.txt")
        assert_equal(String(v.literal.value), "data/in.txt")
        assert_true(Bool(v.opt_route))
        assert_equal(v.opt_route.value().target.value, "10.0.0.1:80")
        assert_true(v.opt_route.value().tls)
        assert_true(Bool(v.opt_secret))
        assert_equal(v.opt_secret.value().expose(), "hidden-opt")
        assert_equal(v.opt_u32.value(), UInt32(42000))
        assert_equal(len(v.tags.value), 2)
        assert_true("alpha" in v.tags.value and "beta" in v.tags.value)
        assert_equal(v.ports.value["http"], UInt16(80))
        assert_equal(v.ports.value["https"], UInt16(443))
        assert_equal(len(v.paths.value), 1)
        assert_equal(String(v.paths.value[0]), "a/b.txt")

        clic.validate(v)

        # `min_u128` bound above Int128.MAX rejects smaller value.
        var small_u128_args: List[String] = [
            "--config",
            String(cfg),
            "--big-u128",
            "100",
        ]
        var small_res = clic.parse_from[Pr44GenericApp](small_u128_args)
        assert_true(small_res.is_err())
        assert_equal(small_res.err.kind, "validation")

        # `Outcome.unwrap()` raises typed `ClicError` preserving `kind`, `exit_code`, `issues`.
        var unwrap_caught = False
        try:
            var _ = small_res.unwrap()
        except ce:
            unwrap_caught = True
            assert_equal(ce.kind, "validation")
            assert_equal(ce.exit_code, clic.EXIT_ERROR)
            assert_true(len(ce.issues) > 0)
            assert_true(ce == small_res.err)
            assert_true(String(ce.issues[0]).byte_length() > 0)
        assert_true(unwrap_caught)

        # `Outcome[NonDefaultVal]` compiles and works without `Defaultable`.
        var nd_exit = clic.Outcome[NonDefaultVal].exit("hi", EXIT_OK)
        assert_true(nd_exit.is_exit())
        var nd_run = clic.Outcome[NonDefaultVal](
            NonDefaultVal(7), List[String](), List[clic.Warning]()
        )
        assert_equal(nd_run.value().x, 7)

        # `Opt` conditional `Equatable`, `Comparable`, `Writable`, `Boolable`.
        var o1 = Opt[Int](5)
        var o2 = Opt[Int](10)
        assert_true(o1 == Opt[Int](5))
        assert_true(o1 < o2)
        assert_equal(String(o1), "5")
        assert_true(Bool(o1))
        assert_false(Bool(Opt[Int](0)))

        # `Map`, `Seq`, `Maybe`, `Tup` ergonomics + `ordered()` on `Dict[String, V]`.
        var m = Map[Int]()
        m["a"] = 1
        m["b"] = 2
        assert_true("a" in m)
        assert_equal(m["a"], 1)
        assert_equal(m.get_ref("b"), 2)
        var m2 = m.copy()
        assert_true(m == m2)

        var seq = Seq[Int]()
        seq.append(3)
        seq.append(4)
        seq[0] = 30
        assert_equal(seq[0], 30)
        assert_equal(String(seq), "[30, 4]")

        var mb = Maybe[Int](9)
        assert_true(Bool(mb))
        assert_equal(mb.value_ref(), 9)
        assert_equal(String(mb), "9")

        var tup = Tup[String, Int]((String("x"), 2))
        assert_true(tup == Tup[String, Int]((String("x"), 2)))
        assert_equal(String(tup), "(x, 2)")

        var d_ord: List[String] = ["https", "http"]
        var ordered_ports = clic.ordered(
            v.ports.value, Optional[List[String]](d_ord^)
        )
        assert_equal(len(ordered_ports), 2)
        assert_equal(ordered_ports[0], UInt16(443))
        assert_equal(ordered_ports[1], UInt16(80))

        # `ordered` raises typed `ClicError` on ambiguity.
        var ord_caught = False
        try:
            var _ = clic.ordered(v.ports.value, None)
        except oe:
            ord_caught = True
            assert_equal(oe.kind, "validation")
            assert_equal(len(oe.issues), 1)
        assert_true(ord_caught)
    finally:
        _cleanup(tmp)


# ---------------------------------------------------------------------------
# 23. Safe ArcPointer hooks, schema fixes, Written.resolve, json.mojo
#     hardening, and executable-relative binary resolution
# ---------------------------------------------------------------------------


struct _Pr44Prompter(clic.Prompter):
    var answers: List[Optional[String]]
    var idx: Int
    var seen_paths: List[String]
    var seen_errors: List[String]

    def __init__(out self, var answers: List[Optional[String]]):
        self.answers = answers^
        self.idx = 0
        self.seen_paths = List[String]()
        self.seen_errors = List[String]()

    def is_interactive(self) -> Bool:
        return True

    def prompt(mut self, req: clic.PromptRequest) raises -> Optional[String]:
        var p = String()
        for i in range(len(req.path)):
            if i > 0:
                p += "."
            p += req.path[i]
        self.seen_paths.append(p)
        if self.idx >= len(self.answers):
            return None
        var ans = self.answers[self.idx]
        self.idx += 1
        return ans

    def report_error(mut self, message: String):
        self.seen_errors.append(message)


struct _Pr44CountingFmt(clic.ConfigFormat):
    var parse_calls: Int
    var ser_calls: Int

    def __init__(out self):
        self.parse_calls = 0
        self.ser_calls = 0

    def extensions(self) -> List[String]:
        var exts: List[String] = ["mykv"]
        return exts^

    def parse(mut self, text: String, name: String) raises -> String:
        self.parse_calls += 1
        return '{"host":"from-trait-fmt"}'

    def can_serialize(self) -> Bool:
        return True

    def serialize(mut self, table_json: String) raises -> String:
        self.ser_calls += 1
        return "fmt-out=" + table_json + "\n"


def _not_thirteen(p: UInt16) raises:
    if p == UInt16(13):
        raise Error("port 13 is unlucky")


@fieldwise_init
struct Pr44PortVariant(ClicVariant, Copyable, Defaultable, Deinitable):
    var port: Opt[UInt16, min=1, max=65535, validate=_not_thirteen]

    @staticmethod
    def clic_variant() -> VariantInfo:
        return VariantInfo(name="port", newtype=True)


@fieldwise_init
struct Pr44OffVariant(Copyable, Defaultable, Deinitable):
    pass


@fieldwise_init
struct Pr44InnerNoCli(ClicSubcommand, Copyable, Defaultable, Deinitable):
    var secret_flag: Opt[String, default = Optional[String]("inner-def")]

    @staticmethod
    def clic_subcommand() -> SubcommandInfo:
        return SubcommandInfo(no_cli=True)


@fieldwise_init
struct Pr44OuterNoCli(ClicSubcommand, Copyable, Defaultable, Deinitable):
    var inner: Flatten[Pr44InnerNoCli]
    var exposed: Opt[String, cli=True, default = Optional[String]("exp-def")]

    @staticmethod
    def clic_subcommand() -> SubcommandInfo:
        return SubcommandInfo(no_cli=True)


@fieldwise_init
struct Pr44NestedWithPack(Copyable, Defaultable, Deinitable):
    var level: Opt[Verbosity, default = Optional[Verbosity](Verbosity(LogLevel.WARN))]


@fieldwise_init
struct Pr44FixApp(ClicCommand, Copyable, Defaultable, Deinitable):
    var host: Opt[
        String,
        doc="Target host name with a deliberately verbose description to verify help_width wrapping behavior",
        default = Optional[String]("localhost"),
    ]
    var env_secret: Opt[Secret[String], choices="prod,staging"]
    var opt_choice: Opt[Optional[String], choices="a,b"]
    var verbosity: Opt[Verbosity, default = Optional[Verbosity](Verbosity(LogLevel.INFO))]
    var target: Opt[
        ValueEnum[Pr44OffVariant, Pr44PortVariant],
        default = Optional[ValueEnum[Pr44OffVariant, Pr44PortVariant]](
            ValueEnum[Pr44OffVariant, Pr44PortVariant].of(Pr44OffVariant())
        ),
    ]
    var flat_nested: Flatten[Pr44OuterNoCli]
    var nested_pack: Pr44NestedWithPack

    @staticmethod
    def clic_command() -> Command:
        return Command(name="mojopr44b", interactive=True)


def test_mojo_safe_hooks_schema_fixes_json_and_binary_distribution() raises:
    from clic.json import parse_json

    # 1. `Written.resolve()` preserves absolute paths without prepending `folder`.
    var abs_w = Written(String("/var/data/file.txt"), Optional[String]("/etc/app"))
    assert_equal(abs_w.resolve(), "/var/data/file.txt")
    var rel_w = Written(String("sub/file.txt"), Optional[String]("/etc/app"))
    assert_equal(rel_w.resolve(), "/etc/app/sub/file.txt")

    # 2. `json.mojo` UTF-16 surrogates, negative 128-bit ints, and non-finite float to_json.
    var emoji_doc = parse_json('"\\uD83D\\uDE00"')
    assert_equal(emoji_doc.as_string(emoji_doc.root), "😀")

    var bad_surrogates: List[String] = [
        '"\\uD83D"',
        '"\\uD83D\\u0041"',
        '"\\uDC00"',
    ]
    for i in range(len(bad_surrogates)):
        var failed = False
        try:
            var _ = parse_json(bad_surrogates[i])
        except:
            failed = True
        assert_true(failed)

    var neg_i128 = parse_json("-170141183460469231731687303715884105728")
    assert_equal(neg_i128.as_int128(neg_i128.root), Int128.MIN)
    var neg_huge = parse_json("-999999999999999999999999999999999999999")
    assert_true(neg_huge.as_float(neg_huge.root) < -1e30)
    var pos_u128 = parse_json("340282366920938463463374607431768211455")
    assert_equal(pos_u128.as_uint128(pos_u128.root), UInt128.MAX)

    # 3. Schema fixes:
    #    - `Opt[Secret[String], choices=...]` preserves `Secret` (rejects CLI, redacts)
    #    - `Opt[Optional[String], choices=...]` stays optional
    #    - `Opt[Verbosity, default=INFO]` auto-flattens with INFO default
    #    - `ValueEnum` newtype with `Opt` preserves newtype syntax + constraints + validator
    #    - Nested `Flatten[OuterNoCli]` -> `Flatten[InnerNoCli]` compiles with no duplicate keys
    var env = Dict[String, String]()
    env["MOJOPR44B_ENV_SECRET"] = "prod"

    # Secret choice cannot be passed via CLI without `allow_cli`.
    var cli_sec_args: List[String] = ["--env-secret", "prod"]
    var cli_sec_res = clic.parse_from[Pr44FixApp](cli_sec_args)
    assert_true(cli_sec_res.is_err())
    assert_equal(cli_sec_res.err.kind, "operation")
    assert_true("secret" in cli_sec_res.err.message)

    # `--print-config` redacts `Opt[Secret[String], choices=...]`.
    var pc_args: List[String] = ["--print-config"]
    var pc_res = clic.parse_from[Pr44FixApp](pc_args, env)
    assert_true(pc_res.is_exit())
    assert_true("<redacted>" in pc_res.stdout)
    assert_false('"prod"' in pc_res.stdout)

    # Valid run with newtype `--target.port 8443`, nested `--nested-pack.level debug`,
    # nested Flatten, and Opt[Verbosity].
    var ok_args: List[String] = [
        "--target.port",
        "8443",
        "--exposed",
        "cli-ok",
        "--nested-pack.level",
        "debug",
    ]
    var ok_res = clic.parse_from[Pr44FixApp](ok_args, env)
    assert_true(ok_res.is_run())
    assert_equal(ok_res.value().env_secret.value.expose(), "prod")
    assert_false(Bool(ok_res.value().opt_choice.value))
    assert_equal(ok_res.value().verbosity.value.level, LogLevel.INFO)
    assert_equal(ok_res.value().nested_pack.level.value.level, LogLevel.DEBUG)
    assert_true(ok_res.value().target.value.is_a[Pr44PortVariant]())
    assert_equal(
        ok_res.value().target.value.get_ref[Pr44PortVariant]().port.value,
        UInt16(8443),
    )
    assert_equal(ok_res.value().flat_nested.value.exposed.value, "cli-ok")
    assert_equal(
        ok_res.value().flat_nested.value.inner.value.secret_flag.value,
        "inner-def",
    )
    clic.validate(ok_res.value())

    # Newtype `Opt` constraint (`min=1`) and custom validator (`!= 13`) run on parse & validate.
    var bad_nt_min_args: List[String] = ["--target.port", "0"]
    var bad_nt_min = clic.parse_from[Pr44FixApp](bad_nt_min_args, env)
    assert_true(bad_nt_min.is_err())
    assert_equal(bad_nt_min.err.kind, "validation")

    var bad_nt_val_args: List[String] = ["--target.port", "13"]
    var bad_nt_val = clic.parse_from[Pr44FixApp](bad_nt_val_args, env)
    assert_true(bad_nt_val.is_err())
    assert_true("unlucky" in bad_nt_val.err.message)

    var direct_bad = ok_res.value().copy()
    direct_bad.target.value.set(Pr44PortVariant(port=UInt16(13)))
    var direct_chk = clic.check(direct_bad)
    assert_true(Bool(direct_chk))
    assert_true("unlucky" in direct_chk.value().message)

    # Nested `no_cli` inside nested `Flatten` rejects `--secret-flag`.
    var bad_flat_args: List[String] = ["--secret-flag", "nope"]
    var bad_flat = clic.parse_from[Pr44FixApp](bad_flat_args, env)
    assert_true(bad_flat.is_err())

    # 4. `ParseOptions.with_help_width` wraps help narrower than wide width.
    var h_args: List[String] = ["--help"]
    var narrow = clic.parse_from[Pr44FixApp](
        h_args, options=ParseOptions().with_help_width(45)
    )
    var wide = clic.parse_from[Pr44FixApp](
        h_args, options=ParseOptions().with_help_width(140)
    )
    assert_true(narrow.is_exit() and wide.is_exit())
    assert_true(
        len(narrow.stdout.split("\n")) > len(wide.stdout.split("\n"))
    )

    # 5. Lifetime-safe `Prompter` trait & `ConfigFormat` trait via `ArcPointer` +
    #    `mock_prompts` with `None` (EOF) overriding an existing `prompter`.
    var p_ans: List[Optional[String]] = [
        Optional[String]("bad-choice"),
        Optional[String]("staging"),
    ]
    var p_impl = ArcPointer(_Pr44Prompter(p_ans^))
    var fmt_impl = ArcPointer(_Pr44CountingFmt())
    var tmp = _make_temp_dir("pr44b")
    try:
        (tmp / "c.mykv").write_text("dummy")
        var trait_opts = (
            ParseOptions()
            .with_cwd(String(tmp))
            .with_prompter(PrompterSpec.from_prompter(p_impl))
            .with_format(FormatSpec.from_format(fmt_impl))
        )
        var cfg_args: List[String] = ["-c", "c.mykv"]
        var tr_res = clic.parse_from[Pr44FixApp](cfg_args, options=trait_opts)
        assert_true(tr_res.is_run())
        assert_equal(tr_res.value().host.value, "from-trait-fmt")
        assert_equal(tr_res.value().env_secret.value.expose(), "staging")
        assert_equal(fmt_impl[].parse_calls, 1)
        assert_equal(len(p_impl[].seen_paths), 2)
        assert_equal(len(p_impl[].seen_errors), 1)

        # `mock_prompts=[None]` mocks EOF and overrides `prompter` on `options`.
        var eof_mocks: List[Optional[String]] = [None]
        var eof_res = clic.parse_from[Pr44FixApp](
            List[String](), options=trait_opts, mock_prompts=eof_mocks^
        )
        assert_true(eof_res.is_err())
        assert_equal(eof_res.err.kind, "cancelled")

        # 6. Executable-relative `libclic_ffi` resolution for standalone `mojo build` binary.
        var dist_bin_dir = tmp / "dist" / "bin"
        var dist_lib_dir = tmp / "dist" / "lib"
        makedirs(dist_bin_dir, exist_ok=True)
        makedirs(dist_lib_dir, exist_ok=True)
        var app_src = tmp / "standalone.mojo"
        app_src.write_text(
            "import clic\n"
            + "from clic import ClicCommand, Command, Opt\n"
            + "@fieldwise_init\n"
            + "struct App(Copyable, Deinitable, Defaultable, ClicCommand):\n"
            + "    var n: Opt[Int, default=Optional[Int](1)]\n"
            + "    @staticmethod\n"
            + "    def clic_command() -> Command:\n"
            + '        return Command(name="standalone")\n'
            + "def main() raises:\n"
            + "    var c = clic.parse[App]()\n"
            + "    print(c.n)\n"
        )
        var built_bin = dist_bin_dir / "standalone"
        var _ = sh_run(
            "mojo build -I mojo '"
            + String(app_src)
            + "' -o '"
            + String(built_bin)
            + "'"
        )
        var _ = sh_run(
            'cp "$CLIC_FFI_LIB" \'' + String(dist_lib_dir) + "/'"
        )
        var rel_out = sh_run(
            "cd /tmp && env -u CLIC_FFI_LIB '"
            + String(built_bin)
            + "' --n 42"
        )
        assert_equal(rel_out, "42")

        # 7. Compile-time schema guards reject invalid patterns loudly.
        var bad_snippets: List[String] = [
            "import clic\nfrom clic import Opt\n@fieldwise_init\nstruct B(Copyable, Defaultable, Deinitable):\n    var x: Opt[Int, cli_only=True, config_only=True]\ndef main():\n    var _ = clic.parse_from[B](List[String]())\n",
            "import clic\nfrom clic import Opt\n@fieldwise_init\nstruct B(Copyable, Defaultable, Deinitable):\n    var x: Opt[Int, choices='a,b']\ndef main():\n    var _ = clic.parse_from[B](List[String]())\n",
            "import clic\n@fieldwise_init\nstruct B(Copyable, Defaultable, Deinitable):\n    var x: Tuple[String, Int]\ndef main():\n    var _ = clic.parse_from[B](List[String]())\n",
            "import clic\nfrom clic import Subcommand\n@fieldwise_init\nstruct S1(Copyable, Defaultable, Deinitable):\n    pass\n@fieldwise_init\nstruct B(Copyable, Defaultable, Deinitable):\n    var a: Subcommand[S1]\n    var b: Subcommand[S1]\ndef main():\n    var _ = clic.parse_from[B](List[String]())\n",
        ]
        for i in range(len(bad_snippets)):
            var bad_file = tmp / ("bad_" + String(i) + ".mojo")
            bad_file.write_text(bad_snippets[i])
            var check_rc = sh_run(
                "mojo -I mojo '"
                + String(bad_file)
                + "' >/dev/null 2>&1; echo $?"
            )
            assert_true(check_rc != "0")
    finally:
        _cleanup(tmp)


def main() raises:
    test_full_pipeline_layers_packs_secrets_paths_and_meta_actions()
    test_overrides_bare_and_both_syntaxes()
    test_custom_format_prompter_live_validator_tuples_and_direct_validate()
    test_value_enums_and_unbounded_subcommands()
    test_ordered_and_exit_helpers()
    test_nested_subcommands_yaml_and_schema_collision_checks()
    test_process_entrypoint_and_readme_example()
    test_source_controls_and_remaps()
    test_kebab_case_matches_shared_corpus()
    test_mojo_uint64_max_and_flattened_no_cli()
    test_mojo_no_negate_dotted_bool_and_inline_merge()
    test_mojo_prompt_secret_fails_closed()
    test_mojo_abi_v2_floats_no_config_and_prompting()
    test_mojo_custom_leaf_parser()
    test_mojo_container_validators_deprecations_and_hidden_remaps()
    test_mojo_structured_prompter_yaml_render_and_custom_format_serialize()
    test_mojo_subcommand_aliases_default_external_and_cli_grammar_extensions()
    test_mojo_config_layers_stdin_discovery_and_env_fallbacks()
    test_mojo_constraints_len_gt_lt_unique_and_dotted_defaulted_relations()
    test_mojo_help_formatting_diff_config_scoped_default_and_schema()
    test_mojo_secret_file_and_interactive_prompting_completeness()
    test_mojo_generic_containers_128bit_paths_and_ergonomics()
    test_mojo_safe_hooks_schema_fixes_json_and_binary_distribution()
    print("all 23 full-parity mojo clic test suites passed")
