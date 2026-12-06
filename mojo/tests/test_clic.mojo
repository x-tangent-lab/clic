"""End-to-end tests for Mojo `clic` bindings backed by `libclic_ffi`."""

from std.collections import Dict, List, Optional
from std.os import makedirs
from std.pathlib import Path as OsPath
from std.subprocess import run as sh_run
from std.tempfile import gettempdir
from std.testing import assert_equal, assert_false, assert_true

import clic
from clic import (
    EXIT_OK,
    ClicCommand,
    ClicSubcommand,
    Color,
    Command,
    Discover,
    Flatten,
    Format,
    Map,
    Maybe,
    Meta,
    Opt,
    Path,
    Secret,
    Seq,
    Subcommand,
    SubcommandInfo,
    Verbosity,
    Written,
    ordered,
)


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
            meta=Meta(prefix="clic", unset="clear"),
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
        ref cli = out.value
        assert_equal(cli.verbosity.level, "debug")
        assert_equal(cli.color.value, "always")
        assert_equal(cli.fmt.value, "json")
        assert_equal(cli.token.value.expose(), "top-secret")
        assert_equal(String(cli.token.value), '"<redacted>"')
        assert_true(Bool(cli.unset))
        assert_equal(cli.unset.value(), "draft")
        assert_equal(len(out.warnings), 1)
        assert_true("SVC_SERVE__PORT" in out.warnings[0])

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

        # Built-in meta-actions honor `Meta(prefix="clic", unset="clear")`.
        var help_args: List[String] = ["--help"]
        var help_out = clic.parse_from[ServiceCli](help_args, cwd=String(tmp))
        assert_true(help_out.is_exit())
        assert_equal(help_out.code, EXIT_OK)
        assert_true("--clear <path>" in help_out.stdout)
        assert_true("--clic-print-config" in help_out.stdout)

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

        # Secret passed on CLI is rejected without leaking the secret value.
        var secret_rejected = False
        var secret_err = String()
        try:
            var bad_args: List[String] = ["--token=NEVER_LEAK_THIS", "status"]
            _ = clic.parse_from[ServiceCli](bad_args, cwd=String(tmp))
        except e:
            secret_rejected = True
            secret_err = String(e)
        assert_true(secret_rejected)
        assert_false("NEVER_LEAK_THIS" in secret_err)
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
    assert_equal(out.value.port.value, UInt16(9000))
    assert_equal(out.value.unset.value(), "user-val")
    assert_true(out.value.help)
    assert_equal(len(out.value.tags.value), 2)
    assert_equal(out.value.tags.value[0], "a")
    assert_equal(out.value.tags.value[1], "b")
    assert_equal(
        out.value.routes.value.get("api.v1").target.value, "10.0.0.1:443"
    )
    assert_equal(out.value.target.value.value(), "https://example.com/?a=1")

    # `--port` is rejected with a hint to use `port=<value>`.
    var rejected = False
    var err_msg = String()
    try:
        var flag_args: List[String] = ["--port", "80"]
        _ = clic.parse_from[BareTool](flag_args)
    except e:
        rejected = True
        err_msg = String(e)
    assert_true(rejected)
    assert_true("port=<value>" in err_msg)

    # `overrides="both"` mixes flags, bare overrides, and unknown `k=v` positionals.
    var both_args: List[String] = [
        "--port",
        "3000",
        "routes.web.target=127.0.0.1:80",
        "foo=bar",
    ]
    var both_out = clic.parse_from[BothTool](both_args)
    assert_true(both_out.is_run())
    assert_equal(both_out.value.port.value, 3000)
    assert_equal(
        both_out.value.routes.value.get("web").target.value, "127.0.0.1:80"
    )
    assert_equal(len(both_out.value.extra.value), 1)
    assert_equal(both_out.value.extra.value[0], "foo=bar")


# ---------------------------------------------------------------------------
# 3. Flatten, Written, mock interactive prompts, and direct `validate()`
# ---------------------------------------------------------------------------


@fieldwise_init
struct Auth(Copyable, Defaultable, Deinitable):
    var token: Optional[String]
    var refresh: Opt[Bool, requires="token"]


@fieldwise_init
struct Wizard(ClicCommand, Copyable, Defaultable, Deinitable):
    var workers: Opt[Int, min=2, max=16]
    var pin: Opt[Secret[Int], min=100]
    var mode: Opt[String, choices="fast,safe", default="fast"]
    var alpha: Opt[Optional[String], conflicts_with="beta"]
    var beta: Optional[String]
    var auth: Flatten[Auth]
    var note: Optional[Written]
    var routes: Opt[Map[Route], default_empty=True]
    var backups: Opt[Seq[Route], default_empty=True]
    var fallback: Maybe[Route]

    @staticmethod
    def clic_command() -> Command:
        return Command(name="wiz", interactive=True)


def test_flattened_structs_written_prompts_and_direct_validate() raises:
    var tmp = _make_temp_dir("wiz")
    try:
        # 1. Mock interactive prompts re-prompt on invalid bounds (`99` -> `4`) and collect secrets.
        var p_args: List[String] = [
            "--note",
            "hello.txt",
            "--fallback.target=127.0.0.1:8081",
        ]
        var prompts: List[String] = ["99", "4", "4242"]
        var prompted = clic.parse_from[Wizard](
            p_args,
            cwd=String(tmp),
            mock_prompts=Optional[List[String]](prompts^),
        )
        assert_true(prompted.is_run())
        assert_equal(prompted.value.workers.value, 4)
        assert_equal(prompted.value.pin.value.expose(), 4242)
        assert_true(Bool(prompted.value.note))
        assert_equal(prompted.value.note.value().text, "hello.txt")
        assert_equal(prompted.value.note.value().folder.value(), String(tmp))
        assert_equal(
            prompted.value.note.value().resolve(), String(tmp / "hello.txt")
        )
        assert_true(prompted.value.fallback.has_value())
        assert_equal(
            prompted.value.fallback.value().target.value, "127.0.0.1:8081"
        )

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
            routes=good_routes^,
            backups=good_backups^,
            fallback=Maybe[Route](
                Route(target=String("127.0.0.1:82"), tls=False)
            ),
        )
        clic.validate(valid)

        # 3. Direct instantiation with multiple violations collects all issues & redacts secret.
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
            routes=bad_routes^,
            backups=Seq[Route](),
            fallback=Maybe[Route](),
        )
        var failed = False
        var rendered = String()
        try:
            clic.validate(invalid)
        except e:
            failed = True
            rendered = String(e)
        assert_true(failed)
        assert_false("42" in rendered)
        assert_true("value 17 must be at most 16" in rendered)
        assert_true("value must be at least 100" in rendered)
        assert_true("`alpha` cannot be used together with `beta`" in rendered)
        assert_true("`refresh` requires `token` to be set" in rendered)
        assert_true("value must not be empty" in rendered)
        assert_true("did you mean `fast`" in rendered)
    finally:
        _cleanup(tmp)


# ---------------------------------------------------------------------------
# 4. `ordered()` helper matches Rust behavior
# ---------------------------------------------------------------------------


def test_ordered_helper_matches_rust_behavior() raises:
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

    var ambiguous = False
    try:
        _ = ordered(mapping, None)
    except:
        ambiguous = True
    assert_true(ambiguous)

    var dup = False
    try:
        var dup_keys: List[String] = ["web", "web"]
        _ = ordered(mapping, Optional[List[String]](dup_keys^))
    except:
        dup = True
    assert_true(dup)


# ---------------------------------------------------------------------------
# 5. Nested subcommands, YAML config, custom subcommand name, collision check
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
        assert_equal(out.value.cmd.active_name(), "db")
        var db = out.value.cmd.get[Db]()
        assert_equal(db.action.active_name(), "run-migration")
        var mig = db.action.get[Migrate]()
        assert_true(mig.dry_run)
        assert_equal(mig.steps.value, 3)

        # Direct construction with `Subcommand.of` + `clic.validate` validates active subcommand.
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

        # Colliding built-in flag is caught immediately by clic schema validation.
        var collided = False
        var err_msg = String()
        try:
            _ = clic.parse_from[BadCli](List[String]())
        except e:
            collided = True
            err_msg = String(e)
        assert_true(collided)
        assert_true("collides with built-in `--config`" in err_msg)
    finally:
        _cleanup(tmp)


# ---------------------------------------------------------------------------
# 6. Process entrypoint `clic.parse[T]()`: argv, process env, stdout/stderr, exit codes
# ---------------------------------------------------------------------------


def test_process_entrypoint_stdout_stderr_and_exit_codes() raises:
    var tmp = _make_temp_dir("proc")
    try:
        var script = tmp / "echo_cli.mojo"
        script.write_text(
            "import clic\n"
            "from clic import ClicCommand, Command, Opt\n"
            "@fieldwise_init\n"
            "struct Echo(Copyable, Deinitable, Defaultable, ClicCommand):\n"
            '    var port: Opt[Int, short="p", min=1, default=8080]\n'
            '    var msg: Opt[String, default="hi"]\n'
            "    @staticmethod\n"
            "    def clic_command() -> Command:\n"
            '        return Command(name="echo", version="1.0.0")\n'
            "def main() raises:\n"
            "    var args = clic.parse[Echo]()\n"
            '    print(String(args.port.value) + ":" + args.msg.value)\n'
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
    finally:
        _cleanup(tmp)


def test_readme_example_runs() raises:
    var tmp = _make_temp_dir("readme")
    try:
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
        var out = sh_run(
            "API_TOKEN=secret mojo -I mojo '"
            + String(example)
            + "' -vv serve -p 9000 --routes.web.target=127.0.0.1:80"
            " --routes.web.tls=true"
        )
        assert_equal(out, 'debug "<redacted>" 9000 fast')
    finally:
        _cleanup(tmp)


def main() raises:
    test_full_pipeline_layers_packs_secrets_paths_and_meta_actions()
    test_overrides_bare_and_both_syntaxes()
    test_flattened_structs_written_prompts_and_direct_validate()
    test_ordered_helper_matches_rust_behavior()
    test_nested_subcommands_yaml_and_schema_collision_checks()
    test_process_entrypoint_stdout_stderr_and_exit_codes()
    test_readme_example_runs()
    print("all 7 mojo clic test suites passed")
