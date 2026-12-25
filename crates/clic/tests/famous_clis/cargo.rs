//! Famous CLI example 10: `cargo` (1.85.0).
//! Exercises `discover(walk_up, local, stop_at = [".git"])`, multi-stem
//! `config_name`, `local` root options (`-C`, `--list`, `--explain`),
//! shared flattened option groups, subcommand `alias`, `last` positionals,
//! `external` catch-all subcommand, wildcard `remap("profiles.*" => "profile.*")`,
//! `strict_env`, `min_len`/`max_len`/`unique`, and `Verbosity` + `Color` packs.

use std::collections::BTreeMap;
use std::ffi::OsString;

use clic::{Clic, Color, Verbosity};

#[derive(Debug, Default, PartialEq, Clic)]
pub struct BuildProfile {
    #[clic(default = 0, max = 3)]
    pub opt_level: u8,
    pub lto: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Clic)]
pub enum MessageFormat {
    Human,
    Short,
    Json,
    JsonDiagnosticShort,
    JsonDiagnosticRenderedAnsi,
    JsonRenderDiagnostics,
}

#[derive(Debug, Clone, Copy, PartialEq, Clic)]
pub enum LocateMessageFormat {
    Json,
    Plain,
}

#[derive(Debug, Clone, Copy, PartialEq, Clic)]
pub enum DocOutputFormat {
    Html,
    Json,
}

#[derive(Debug, Clone, Copy, PartialEq, Clic)]
pub enum PackageMessageFormat {
    Human,
    Json,
}

#[derive(Debug, Clone, Copy, PartialEq, Clic)]
pub enum VcsKind {
    Git,
    Hg,
    Pijul,
    Fossil,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Clic)]
pub enum Edition {
    #[clic(name = "2015")]
    E2015,
    #[clic(name = "2018")]
    E2018,
    #[clic(name = "2021")]
    E2021,
    #[clic(name = "2024")]
    E2024,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Clic)]
pub enum TreePrefix {
    Depth,
    #[default]
    Indent,
    None,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Clic)]
pub enum TreeCharset {
    #[default]
    Utf8,
    Ascii,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Clic)]
pub enum ConfigGetFormat {
    #[default]
    Toml,
    Json,
    JsonValue,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Clic)]
pub enum MergedMode {
    #[default]
    Yes,
    No,
}

#[derive(Debug, Default, PartialEq, Clic)]
pub struct FeatureSelection {
    /// Space or comma separated list of features to activate
    #[clic(
        short = 'F',
        delimiter = ',',
        min_len = 1_usize,
        max_len = 8_usize,
        unique
    )]
    pub features: Option<Vec<String>>,
    /// Activate all available features
    pub all_features: bool,
    /// Do not activate the `default` feature
    #[clic(no_negate)]
    pub no_default_features: bool,
}

#[derive(Debug, Default, PartialEq, Clic)]
pub struct PackageSelection {
    /// Package(s) to operate on
    #[clic(short = 'p', default)]
    pub package: Vec<String>,
    /// Operate on all packages in the workspace
    #[clic(alias = "all")]
    pub workspace: bool,
    /// Exclude packages from the operation
    #[clic(default)]
    pub exclude: Vec<String>,
}

#[derive(Debug, Default, PartialEq, Clic)]
pub struct TargetSelection {
    /// Select only this package's library
    pub lib: bool,
    /// Select all binaries
    pub bins: bool,
    /// Select only the specified binary
    #[clic(default)]
    pub bin: Vec<String>,
    /// Select all examples
    pub examples: bool,
    /// Select only the specified example
    #[clic(default)]
    pub example: Vec<String>,
    /// Select all test targets
    pub tests: bool,
    /// Select only the specified test target
    #[clic(default)]
    pub test: Vec<String>,
    /// Select all benchmark targets
    pub benches: bool,
    /// Select only the specified benchmark target
    #[clic(default)]
    pub bench: Vec<String>,
    /// Select all targets
    pub all_targets: bool,
}

#[derive(Debug, Default, PartialEq, Clic)]
pub struct CompilationOpts {
    /// Number of parallel jobs
    #[clic(short = 'j', min = 1)]
    pub jobs: Option<u32>,
    /// Do not abort the build as soon as there is an error
    pub keep_going: bool,
    /// Build artifacts in release mode, with optimizations
    #[clic(short = 'r')]
    pub release: bool,
    /// Build artifacts with the specified profile
    pub build_profile: Option<String>,
    /// Build for the target tuple
    #[clic(default)]
    pub target: Vec<String>,
    /// Directory for all generated artifacts
    #[clic(value_hint = "dir")]
    pub target_dir: Option<clic::Path>,
    /// Output build graph in JSON (unstable)
    pub unit_graph: bool,
    /// Output a build timing report at the end of the build
    #[clic(default_missing_value = "html")]
    pub timings: Option<String>,
}

#[derive(Debug, Default, PartialEq, Clic)]
pub struct ManifestOpts {
    /// Path to Cargo.toml
    #[clic(short = 'm', value_hint = "path")]
    pub manifest_path: Option<clic::Path>,
    /// Path to Cargo.lock (unstable)
    #[clic(value_hint = "path")]
    pub lockfile_path: Option<clic::Path>,
    /// Ignore `rust-version` specification in packages
    pub ignore_rust_version: bool,
}

#[derive(Debug, Default, PartialEq, Clic)]
pub struct RegistryOpts {
    /// Registry index URL
    pub index: Option<String>,
    /// Registry to use
    pub registry: Option<String>,
}

#[derive(Debug, Default, PartialEq, Clic)]
pub struct SectionOpts {
    /// Operate on dev-dependencies
    pub dev: bool,
    /// Operate on build-dependencies
    pub build: bool,
    /// Operate on target-specific dependencies
    pub target: Option<String>,
}

#[derive(Debug, Default, PartialEq, Clic)]
pub struct GitSourceOpts {
    /// Filesystem path to local crate
    #[clic(value_hint = "dir")]
    pub path: Option<clic::Path>,
    /// Git repository location
    pub git: Option<String>,
    /// Git branch to download the crate from
    pub branch: Option<String>,
    /// Git tag to download the crate from
    pub tag: Option<String>,
    /// Git reference to download the crate from
    pub rev: Option<String>,
}

#[derive(Debug, Default, PartialEq, Clic)]
pub struct CrateTemplateOpts {
    /// Initialize a new repository for the given VCS
    pub vcs: Option<VcsKind>,
    /// Use a binary (application) template
    pub bin: bool,
    /// Use a library template
    pub lib: bool,
    /// Edition to set for the crate generated
    pub edition: Option<Edition>,
    /// Set the resulting package name
    pub name: Option<String>,
    /// Registry to use
    pub registry: Option<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct BuildArgs {
    /// Outputs a future incompatibility report at the end of the build
    pub future_incompat_report: bool,
    /// Error format
    pub message_format: Option<MessageFormat>,
    /// Copy final artifacts to this directory (unstable)
    #[clic(value_hint = "dir")]
    pub artifact_dir: Option<clic::Path>,
    #[clic(flatten)]
    pub packages: PackageSelection,
    #[clic(flatten)]
    pub targets: TargetSelection,
    #[clic(flatten)]
    pub features: FeatureSelection,
    #[clic(flatten)]
    pub compile: CompilationOpts,
    #[clic(flatten)]
    pub manifest: ManifestOpts,
}

#[derive(Debug, PartialEq, Clic)]
pub struct CheckArgs {
    /// Outputs a future incompatibility report at the end of the build
    pub future_incompat_report: bool,
    /// Error format
    pub message_format: Option<MessageFormat>,
    #[clic(flatten)]
    pub packages: PackageSelection,
    #[clic(flatten)]
    pub targets: TargetSelection,
    #[clic(flatten)]
    pub features: FeatureSelection,
    #[clic(flatten)]
    pub compile: CompilationOpts,
    #[clic(flatten)]
    pub manifest: ManifestOpts,
}

#[derive(Debug, PartialEq, Clic)]
pub struct CleanArgs {
    /// Clean only the documentation directory
    pub doc: bool,
    /// Display what would be deleted without deleting anything
    #[clic(short = 'n')]
    pub dry_run: bool,
    /// Package to clean artifacts for
    #[clic(short = 'p', default)]
    pub package: Vec<String>,
    /// Clean artifacts of the workspace members
    pub workspace: bool,
    /// Clean only release artifacts
    #[clic(short = 'r')]
    pub release: bool,
    /// Clean only artifacts of the specified profile
    pub build_profile: Option<String>,
    /// Target tuple to clean output for
    #[clic(default)]
    pub target: Vec<String>,
    /// Directory for all generated artifacts
    #[clic(value_hint = "dir")]
    pub target_dir: Option<clic::Path>,
    #[clic(flatten)]
    pub manifest: ManifestOpts,
}

#[derive(Debug, PartialEq, Clic)]
pub struct DocArgs {
    /// Opens the docs in a browser after the operation
    pub open: bool,
    /// Don't build documentation for dependencies
    #[clic(no_negate)]
    pub no_deps: bool,
    /// Document private items
    pub document_private_items: bool,
    /// The output type to write (unstable)
    pub output_format: Option<DocOutputFormat>,
    /// Error format
    pub message_format: Option<MessageFormat>,
    /// Document only this package's library
    pub lib: bool,
    /// Document all binaries
    pub bins: bool,
    /// Document only the specified binary
    #[clic(default)]
    pub bin: Vec<String>,
    /// Document all examples
    pub examples: bool,
    /// Document only the specified example
    #[clic(default)]
    pub example: Vec<String>,
    #[clic(flatten)]
    pub packages: PackageSelection,
    #[clic(flatten)]
    pub features: FeatureSelection,
    #[clic(flatten)]
    pub compile: CompilationOpts,
    #[clic(flatten)]
    pub manifest: ManifestOpts,
}

#[derive(Debug, PartialEq, Clic)]
pub struct NewArgs {
    #[clic(flatten)]
    pub template: CrateTemplateOpts,
    #[clic(positional, value_hint = "dir")]
    pub path: clic::Path,
}

#[derive(Debug, PartialEq, Clic)]
pub struct InitArgs {
    #[clic(flatten)]
    pub template: CrateTemplateOpts,
    #[clic(positional, value_hint = "dir")]
    pub path: Option<clic::Path>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct AddArgs {
    /// Enable or disable the default features
    #[clic(default = true)]
    pub default_features: bool,
    /// Space or comma separated list of features to activate
    #[clic(short = 'F', delimiter = ',', default)]
    pub features: Vec<String>,
    /// Mark the dependency as optional
    pub optional: bool,
    /// Mark the dependency as public (unstable)
    pub public: bool,
    /// Rename the dependency
    pub rename: Option<String>,
    /// Don't actually write the manifest
    #[clic(short = 'n')]
    pub dry_run: bool,
    /// Package to modify
    #[clic(short = 'p')]
    pub package: Option<String>,
    /// The path base to use when adding from a local crate (unstable)
    pub base: Option<String>,
    /// Package registry for this dependency
    pub registry: Option<String>,
    #[clic(flatten)]
    pub source: GitSourceOpts,
    #[clic(flatten)]
    pub section: SectionOpts,
    #[clic(flatten)]
    pub manifest: ManifestOpts,
    #[clic(positional, default)]
    pub dep_id: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct RemoveArgs {
    /// Don't actually write the manifest
    #[clic(short = 'n')]
    pub dry_run: bool,
    /// Package to remove from
    #[clic(short = 'p')]
    pub package: Option<String>,
    #[clic(flatten)]
    pub section: SectionOpts,
    #[clic(flatten)]
    pub manifest: ManifestOpts,
    #[clic(positional, non_empty)]
    pub dep_id: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct RunArgs {
    /// Error format
    pub message_format: Option<MessageFormat>,
    /// Package with the target to run
    #[clic(short = 'p')]
    pub package: Option<String>,
    /// Name of the bin target to run
    pub bin: Option<String>,
    /// Name of the example target to run
    pub example: Option<String>,
    #[clic(flatten)]
    pub features: FeatureSelection,
    #[clic(flatten)]
    pub compile: CompilationOpts,
    #[clic(flatten)]
    pub manifest: ManifestOpts,
    /// Arguments for the binary or example to run
    #[clic(positional, last, default)]
    pub args: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct TestArgs {
    /// Compile, but don't run tests
    #[clic(no_negate)]
    pub no_run: bool,
    /// Run all tests regardless of failure
    #[clic(no_negate)]
    pub no_fail_fast: bool,
    /// Outputs a future incompatibility report at the end of the build
    pub future_incompat_report: bool,
    /// Error format
    pub message_format: Option<MessageFormat>,
    /// Test only this library's documentation
    pub doc: bool,
    #[clic(flatten)]
    pub packages: PackageSelection,
    #[clic(flatten)]
    pub targets: TargetSelection,
    #[clic(flatten)]
    pub features: FeatureSelection,
    #[clic(flatten)]
    pub compile: CompilationOpts,
    #[clic(flatten)]
    pub manifest: ManifestOpts,
    /// If specified, only run tests containing this string in their names
    #[clic(positional)]
    pub testname: Option<String>,
    /// Arguments for the test binary
    #[clic(positional, last, default)]
    pub args: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct BenchArgs {
    /// Compile, but don't run benchmarks
    #[clic(no_negate)]
    pub no_run: bool,
    /// Run all benchmarks regardless of failure
    #[clic(no_negate)]
    pub no_fail_fast: bool,
    /// Error format
    pub message_format: Option<MessageFormat>,
    #[clic(flatten)]
    pub packages: PackageSelection,
    #[clic(flatten)]
    pub targets: TargetSelection,
    #[clic(flatten)]
    pub features: FeatureSelection,
    #[clic(flatten)]
    pub compile: CompilationOpts,
    #[clic(flatten)]
    pub manifest: ManifestOpts,
    /// If specified, only run benches containing this string in their names
    #[clic(positional)]
    pub benchname: Option<String>,
    /// Arguments for the bench binary
    #[clic(positional, last, default)]
    pub args: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct UpdateArgs {
    /// Don't actually write the lockfile
    #[clic(short = 'n')]
    pub dry_run: bool,
    /// Force updating all dependencies of specified packages as well
    pub recursive: bool,
    /// Update spec to exact version
    pub precise: Option<String>,
    /// Only update the workspace packages
    #[clic(short = 'w')]
    pub workspace: bool,
    #[clic(flatten)]
    pub manifest: ManifestOpts,
    #[clic(positional, default)]
    pub spec: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct SearchArgs {
    /// Limit the number of results
    #[clic(default = 10, min = 1, max = 100)]
    pub limit: u32,
    #[clic(flatten)]
    pub registry: RegistryOpts,
    #[clic(positional, default)]
    pub query: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct PublishArgs {
    /// Perform all checks without uploading
    #[clic(short = 'n')]
    pub dry_run: bool,
    /// Don't verify the contents by building them
    #[clic(no_negate)]
    pub no_verify: bool,
    /// Allow dirty working directories to be packaged
    pub allow_dirty: bool,
    /// Number of parallel jobs
    #[clic(short = 'j', min = 1)]
    pub jobs: Option<u32>,
    /// Do not abort as soon as there is an error
    pub keep_going: bool,
    /// Build for the target tuple
    #[clic(default)]
    pub target: Vec<String>,
    /// Directory for all generated artifacts
    #[clic(value_hint = "dir")]
    pub target_dir: Option<clic::Path>,
    #[clic(flatten)]
    pub registry: RegistryOpts,
    #[clic(flatten)]
    pub packages: PackageSelection,
    #[clic(flatten)]
    pub features: FeatureSelection,
    #[clic(flatten)]
    pub manifest: ManifestOpts,
}

#[derive(Debug, PartialEq, Clic)]
pub struct InstallArgs {
    /// Specify a version to install
    #[clic(long = "vers")]
    pub crate_version: Option<String>,
    /// Directory to install packages into
    #[clic(value_hint = "dir")]
    pub root: Option<clic::Path>,
    /// Force overwriting existing crates or binaries
    #[clic(short = 'f')]
    pub force: bool,
    /// Perform all checks without installing (unstable)
    #[clic(short = 'n')]
    pub dry_run: bool,
    /// Do not save tracking information
    #[clic(no_negate)]
    pub no_track: bool,
    /// List all installed packages and their versions
    pub list: bool,
    /// Error format
    pub message_format: Option<MessageFormat>,
    /// Build in debug mode instead of release mode
    pub debug: bool,
    /// Ignore `rust-version` specification in packages
    pub ignore_rust_version: bool,
    /// Install only the specified binary
    #[clic(default)]
    pub bin: Vec<String>,
    /// Install all binaries
    pub bins: bool,
    /// Install only the specified example
    #[clic(default)]
    pub example: Vec<String>,
    /// Install all examples
    pub examples: bool,
    /// Number of parallel jobs
    #[clic(short = 'j', min = 1)]
    pub jobs: Option<u32>,
    /// Do not abort as soon as there is an error
    pub keep_going: bool,
    /// Install artifacts with the specified profile
    pub build_profile: Option<String>,
    /// Build for the target tuple
    #[clic(default)]
    pub target: Vec<String>,
    /// Directory for all generated artifacts
    #[clic(value_hint = "dir")]
    pub target_dir: Option<clic::Path>,
    /// Output a build timing report at the end of the build
    #[clic(default_missing_value = "html")]
    pub timings: Option<String>,
    #[clic(flatten)]
    pub registry: RegistryOpts,
    #[clic(flatten)]
    pub source: GitSourceOpts,
    #[clic(flatten)]
    pub features: FeatureSelection,
    #[clic(positional, default)]
    pub crates: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct UninstallArgs {
    /// Directory to uninstall packages from
    #[clic(value_hint = "dir")]
    pub root: Option<clic::Path>,
    /// Package to uninstall
    #[clic(short = 'p', default)]
    pub package: Vec<String>,
    /// Only uninstall the specified binary
    #[clic(default)]
    pub bin: Vec<String>,
    #[clic(positional, default)]
    pub spec: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct PackageArgs {
    /// Print files included in a package without making one
    #[clic(short = 'l')]
    pub list: bool,
    /// Don't verify the contents by building them
    #[clic(no_negate)]
    pub no_verify: bool,
    /// Ignore warnings about a lack of human-usable metadata
    #[clic(no_negate)]
    pub no_metadata: bool,
    /// Allow dirty working directories to be packaged
    pub allow_dirty: bool,
    /// Don't include the lock file when packaging
    pub exclude_lockfile: bool,
    /// Output representation (unstable)
    pub message_format: Option<PackageMessageFormat>,
    /// Number of parallel jobs
    #[clic(short = 'j', min = 1)]
    pub jobs: Option<u32>,
    /// Do not abort as soon as there is an error
    pub keep_going: bool,
    /// Build for the target tuple
    #[clic(default)]
    pub target: Vec<String>,
    /// Directory for all generated artifacts
    #[clic(value_hint = "dir")]
    pub target_dir: Option<clic::Path>,
    #[clic(flatten)]
    pub registry: RegistryOpts,
    #[clic(flatten)]
    pub packages: PackageSelection,
    #[clic(flatten)]
    pub features: FeatureSelection,
    #[clic(flatten)]
    pub manifest: ManifestOpts,
}

#[derive(Debug, PartialEq, Clic)]
pub struct FetchArgs {
    /// Fetch dependencies for the target tuple
    #[clic(default)]
    pub target: Vec<String>,
    #[clic(flatten)]
    pub manifest: ManifestOpts,
}

#[derive(Debug, PartialEq, Clic)]
pub struct FixArgs {
    /// Fix in preparation for the next edition
    pub edition: bool,
    /// Fix warnings to migrate to the idioms of an edition
    pub edition_idioms: bool,
    /// Fix code even if it already has compiler errors
    pub broken_code: bool,
    /// Fix code even if a VCS was not detected
    pub allow_no_vcs: bool,
    /// Fix code even if the working directory is dirty or has staged changes
    pub allow_dirty: bool,
    /// Fix code even if the working directory has staged changes
    pub allow_staged: bool,
    /// Error format
    pub message_format: Option<MessageFormat>,
    #[clic(flatten)]
    pub packages: PackageSelection,
    #[clic(flatten)]
    pub targets: TargetSelection,
    #[clic(flatten)]
    pub features: FeatureSelection,
    #[clic(flatten)]
    pub compile: CompilationOpts,
    #[clic(flatten)]
    pub manifest: ManifestOpts,
}

#[derive(Debug, PartialEq, Clic)]
pub struct GenerateLockfileArgs {
    /// Latest publish time allowed for registry packages (unstable)
    pub publish_time: Option<String>,
    #[clic(flatten)]
    pub manifest: ManifestOpts,
}

#[derive(Debug, PartialEq, Clic)]
pub struct InfoArgs {
    #[clic(flatten)]
    pub registry: RegistryOpts,
    #[clic(positional, non_empty)]
    pub spec: String,
}

#[derive(Debug, PartialEq, Clic)]
pub struct LocateProjectArgs {
    /// Locate Cargo.toml of the workspace root
    pub workspace: bool,
    /// Output representation
    pub message_format: Option<LocateMessageFormat>,
    #[clic(flatten)]
    pub manifest: ManifestOpts,
}

#[derive(Debug, PartialEq, Clic)]
pub struct LoginArgs {
    /// Registry to use
    pub registry: Option<String>,
    /// Additional arguments for the credential provider
    #[clic(positional, last, default)]
    pub args: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct MetadataArgs {
    /// Only include resolve dependencies matching the given target tuple
    #[clic(default)]
    pub filter_platform: Vec<String>,
    /// Output information only about workspace members
    #[clic(no_negate)]
    pub no_deps: bool,
    /// Format version
    #[clic(min = 1, max = 1)]
    pub format_version: Option<u8>,
    #[clic(flatten)]
    pub features: FeatureSelection,
    #[clic(flatten)]
    pub manifest: ManifestOpts,
}

#[derive(Debug, PartialEq, Clic)]
pub struct OwnerArgs {
    /// Name of a user or team to invite as an owner
    #[clic(short = 'a', default)]
    pub add: Vec<String>,
    /// Name of a user or team to remove as an owner
    #[clic(short = 'r', default)]
    pub remove: Vec<String>,
    /// List owners of a crate
    #[clic(short = 'l')]
    pub list: bool,
    /// API token to use when authenticating
    pub token: Option<String>,
    #[clic(flatten)]
    pub registry: RegistryOpts,
    #[clic(positional)]
    pub crate_name: Option<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct PkgidArgs {
    /// Argument to get the package ID specifier for
    #[clic(short = 'p')]
    pub package: Option<String>,
    #[clic(flatten)]
    pub manifest: ManifestOpts,
    #[clic(positional)]
    pub spec: Option<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub enum ReportCommand {
    /// Reports any crates which will eventually stop compiling
    FutureIncompatibilities {
        /// Identifier of the report generated by a Cargo command invocation
        id: Option<u32>,
        /// Package to display a report for
        #[clic(short = 'p')]
        package: Option<String>,
    },
    /// Reports the build timings of previous sessions (unstable)
    Timings,
    /// Reports the previous sessions (unstable)
    Sessions,
    /// Reports rebuild reasons from previous sessions (unstable)
    Rebuilds,
}

#[derive(Debug, PartialEq, Clic)]
pub struct RustcArgs {
    /// Output compiler information without compiling
    #[clic(default)]
    pub print: Vec<String>,
    /// Comma separated list of types of crates for the compiler to emit
    #[clic(delimiter = ',', default)]
    pub crate_type: Vec<String>,
    /// Outputs a future incompatibility report at the end of the build
    pub future_incompat_report: bool,
    /// Error format
    pub message_format: Option<MessageFormat>,
    #[clic(flatten)]
    pub packages: PackageSelection,
    #[clic(flatten)]
    pub targets: TargetSelection,
    #[clic(flatten)]
    pub features: FeatureSelection,
    #[clic(flatten)]
    pub compile: CompilationOpts,
    #[clic(flatten)]
    pub manifest: ManifestOpts,
    /// Extra rustc flags
    #[clic(positional, last, default)]
    pub args: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct RustdocArgs {
    /// Opens the docs in a browser after the operation
    pub open: bool,
    /// Error format
    pub message_format: Option<MessageFormat>,
    /// The output type to write (unstable)
    pub output_format: Option<DocOutputFormat>,
    #[clic(flatten)]
    pub packages: PackageSelection,
    #[clic(flatten)]
    pub targets: TargetSelection,
    #[clic(flatten)]
    pub features: FeatureSelection,
    #[clic(flatten)]
    pub compile: CompilationOpts,
    #[clic(flatten)]
    pub manifest: ManifestOpts,
    /// Extra rustdoc flags
    #[clic(positional, last, default)]
    pub args: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct TreeArgs {
    /// The kinds of dependencies to display
    #[clic(short = 'e', delimiter = ',', default)]
    pub edges: Vec<String>,
    /// Invert the tree direction and focus on the given package
    #[clic(short = 'i', default)]
    pub invert: Vec<String>,
    /// Prune the given package from the display of the dependency tree
    #[clic(default)]
    pub prune: Vec<String>,
    /// Maximum display depth of the dependency tree
    pub depth: Option<u32>,
    /// Change the prefix of how each entry is displayed
    #[clic(default = TreePrefix::Indent)]
    pub prefix: TreePrefix,
    /// Do not de-duplicate
    #[clic(no_negate)]
    pub no_dedupe: bool,
    /// Show only dependencies which come in multiple versions
    #[clic(short = 'd')]
    pub duplicates: bool,
    /// Character set to use in output
    #[clic(default = TreeCharset::Utf8)]
    pub charset: TreeCharset,
    /// Format string used for printing dependencies
    #[clic(short = 'f', default = "{p}")]
    pub format: String,
    /// Filter dependencies matching the given target tuple
    pub target: Option<String>,
    #[clic(flatten)]
    pub packages: PackageSelection,
    #[clic(flatten)]
    pub features: FeatureSelection,
    #[clic(flatten)]
    pub manifest: ManifestOpts,
}

#[derive(Debug, PartialEq, Clic)]
pub struct VendorArgs {
    /// Don't delete older crates in the vendor directory
    #[clic(no_negate)]
    pub no_delete: bool,
    /// Additional Cargo.toml to sync and vendor
    #[clic(short = 's', default, value_hint = "path")]
    pub sync: Vec<clic::Path>,
    /// Respect `[source]` config in `.cargo/config`
    pub respect_source_config: bool,
    /// Always include version in subdir name
    pub versioned_dirs: bool,
    #[clic(flatten)]
    pub manifest: ManifestOpts,
    #[clic(positional, value_hint = "dir")]
    pub path: Option<clic::Path>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct YankArgs {
    /// The version to yank or un-yank
    #[clic(long = "vers")]
    pub crate_version: Option<String>,
    /// Undo a yank, putting a version back into the index
    pub undo: bool,
    /// API token to use when authenticating
    pub token: Option<String>,
    #[clic(flatten)]
    pub registry: RegistryOpts,
    #[clic(positional)]
    pub crate_name: Option<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub enum ConfigCommand {
    /// Display a configuration value
    Get {
        /// Display format
        #[clic(default = ConfigGetFormat::Toml)]
        format: ConfigGetFormat,
        /// Display where the config value is defined
        show_origin: bool,
        /// Whether or not to merge config values
        #[clic(default = MergedMode::Yes)]
        merged: MergedMode,
        /// The config key to display
        #[clic(positional)]
        key: Option<String>,
    },
}

#[derive(Debug, PartialEq, Clic)]
pub enum CargoCommand {
    /// Compile the current package
    #[clic(alias = "b")]
    Build(Box<BuildArgs>),
    /// Analyze the current package and report errors, but don't build object files
    #[clic(alias = "c")]
    Check(Box<CheckArgs>),
    /// Remove artifacts that cargo has generated in the past
    Clean(Box<CleanArgs>),
    /// Build this package's and its dependencies' documentation
    #[clic(alias = "d")]
    Doc(Box<DocArgs>),
    /// Create a new cargo package at <path>
    New(Box<NewArgs>),
    /// Create a new cargo package in an existing directory
    Init(Box<InitArgs>),
    /// Add dependencies to a Cargo.toml manifest file
    Add(Box<AddArgs>),
    /// Remove dependencies from a Cargo.toml manifest file
    #[clic(alias = "rm")]
    Remove(Box<RemoveArgs>),
    /// Run a binary or example of the local package
    #[clic(alias = "r")]
    Run(Box<RunArgs>),
    /// Execute all unit and integration tests and build examples
    #[clic(alias = "t")]
    Test(Box<TestArgs>),
    /// Execute all benchmarks of a local package
    Bench(Box<BenchArgs>),
    /// Update dependencies listed in Cargo.lock
    Update(Box<UpdateArgs>),
    /// Search packages in the registry
    Search(Box<SearchArgs>),
    /// Package and upload this package to the registry
    Publish(Box<PublishArgs>),
    /// Install a Rust binary
    Install(Box<InstallArgs>),
    /// Uninstall a Rust binary
    Uninstall(Box<UninstallArgs>),
    /// Assemble the local package into a distributable tarball
    Package(Box<PackageArgs>),
    /// Fetch dependencies of a package from the network
    Fetch(Box<FetchArgs>),
    /// Automatically fix lint warnings reported by rustc
    Fix(Box<FixArgs>),
    /// Generate the lockfile for a package
    GenerateLockfile(Box<GenerateLockfileArgs>),
    /// Display information about a package
    Info(Box<InfoArgs>),
    /// Print a JSON representation of a Cargo.toml file's location
    LocateProject(Box<LocateProjectArgs>),
    /// Log in to a registry
    Login(Box<LoginArgs>),
    /// Remove an API token from the registry locally
    Logout {
        /// Registry to use
        registry: Option<String>,
    },
    /// Output resolved dependencies in machine-readable format
    Metadata(Box<MetadataArgs>),
    /// Manage the owners of a crate on the registry
    Owner(Box<OwnerArgs>),
    /// Print a fully qualified package specification
    Pkgid(Box<PkgidArgs>),
    /// Generate and display various kinds of reports
    Report {
        #[clic(subcommand)]
        action: ReportCommand,
    },
    /// Compile a package, and pass extra options to the compiler
    Rustc(Box<RustcArgs>),
    /// Build a package's documentation, using specified custom flags
    Rustdoc(Box<RustdocArgs>),
    /// Display a tree visualization of a dependency graph
    Tree(Box<TreeArgs>),
    /// Vendor all dependencies for a project locally
    Vendor(Box<VendorArgs>),
    /// Remove a pushed crate from the index
    Yank(Box<YankArgs>),
    /// Inspect configuration values
    Config {
        #[clic(subcommand)]
        action: ConfigCommand,
    },
    /// Forward unknown subcommands to `cargo-*` extensions
    #[clic(external)]
    External(Vec<OsString>),
}

/// Rust package manager CLI modeled after `cargo` 1.85.0.
#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "cargo",
    version = "1.85.0",
    discover(walk_up, local, stop_at = [".git"]),
    config_name = [".cargo-config", "cargo"],
    strict_env,
    remap("profiles.*" => "profile.*")
)]
pub struct CargoCli {
    #[clic(flatten)]
    pub verbosity: Verbosity,
    #[clic(flatten)]
    pub color: Color,
    /// Change to DIRECTORY before doing anything (nightly-only)
    #[clic(short = 'C', local, value_hint = "dir")]
    pub directory: Option<clic::Path>,
    /// Assert that `Cargo.lock` will remain unchanged
    pub locked: bool,
    /// Run without accessing the network
    pub offline: bool,
    /// Equivalent to specifying both --locked and --offline
    pub frozen: bool,
    /// List installed commands
    #[clic(local)]
    pub list: bool,
    /// Provide a detailed explanation of a rustc error message
    #[clic(local)]
    pub explain: Option<String>,
    /// Unstable (nightly-only) flags to Cargo
    #[clic(short = 'Z', long = "unstable", default)]
    pub unstable: Vec<String>,
    #[clic(default)]
    pub profiles: BTreeMap<String, BuildProfile>,
    #[clic(subcommand)]
    pub cmd: CargoCommand,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::famous_clis::support::TempDir;
    use clic::{ErrorKind, LogLevel, Outcome, ParseOptions};

    #[test]
    fn cargo_wildcard_remap_last_args_walk_up_and_external() {
        let tmp = TempDir::new("cargo-ws");
        tmp.write("ws/.git/HEAD", "ref: refs/heads/main\n");
        tmp.write(
            "ws/.cargo-config.toml",
            "[profiles.release]\nopt_level = 3\nlto = true\n",
        );
        let crate_dir = tmp.path().join("ws/crates/app");
        std::fs::create_dir_all(&crate_dir).unwrap();

        let Outcome::Run(parsed) = CargoCli::parse_with(
            [
                "-v",
                "--profile.dev.opt-level=1",
                "build",
                "--release",
                "--features",
                "json,yaml",
            ],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new().with_cwd(&crate_dir),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(parsed.value.verbosity.level(), LogLevel::Info);
        assert_eq!(parsed.value.profiles["release"].opt_level, 3);
        assert!(parsed.value.profiles["release"].lto);
        assert_eq!(parsed.value.profiles["dev"].opt_level, 1);
        let CargoCommand::Build(build) = parsed.value.cmd else {
            panic!("expected Build");
        };
        assert!(build.compile.release);
        assert_eq!(build.features.features.unwrap(), ["json", "yaml"]);

        let Outcome::Run(run) = CargoCli::parse_from(
            ["--no-config", "run", "--bin", "srv", "--", "--port", "8080"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        let CargoCommand::Run(run_args) = run.value.cmd else {
            panic!("expected Run");
        };
        assert_eq!(run_args.bin.as_deref(), Some("srv"));
        assert_eq!(run_args.args, ["--port", "8080"]);

        let Outcome::Run(ext) = CargoCli::parse_from(
            ["--no-config", "watch", "-x", "test"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(
            ext.value.cmd,
            CargoCommand::External(vec![
                OsString::from("watch"),
                OsString::from("-x"),
                OsString::from("test"),
            ])
        );
    }

    #[test]
    fn cargo_aliases_local_root_options_and_nested_commands() {
        let Outcome::Run(alias_b) = CargoCli::parse_from(
            [
                "--no-config",
                "-C",
                "workspace",
                "--locked",
                "-Z",
                "unstable-options",
                "b",
                "-p",
                "core",
                "-r",
                "-j",
                "4",
                "--timings",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert!(
            alias_b
                .value
                .directory
                .as_ref()
                .unwrap()
                .0
                .ends_with("workspace")
        );
        assert!(alias_b.value.locked);
        assert_eq!(alias_b.value.unstable, ["unstable-options"]);
        let CargoCommand::Build(b) = alias_b.value.cmd else {
            panic!("expected Build");
        };
        assert_eq!(b.packages.package, ["core"]);
        assert!(b.compile.release);
        assert_eq!(b.compile.jobs, Some(4));
        assert_eq!(b.compile.timings.as_deref(), Some("html"));

        let Outcome::Run(alias_c) = CargoCli::parse_from(
            ["--no-config", "c", "--workspace", "--all-targets"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        let CargoCommand::Check(c) = alias_c.value.cmd else {
            panic!("expected Check");
        };
        assert!(c.packages.workspace);
        assert!(c.targets.all_targets);

        let Outcome::Run(alias_t) = CargoCli::parse_from(
            ["--no-config", "t", "smoke", "--", "--nocapture"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        let CargoCommand::Test(t) = alias_t.value.cmd else {
            panic!("expected Test");
        };
        assert_eq!(t.testname.as_deref(), Some("smoke"));
        assert_eq!(t.args, ["--nocapture"]);

        let Outcome::Run(alias_d) = CargoCli::parse_from(
            ["--no-config", "d", "--no-deps", "--open"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        let CargoCommand::Doc(d) = alias_d.value.cmd else {
            panic!("expected Doc");
        };
        assert!(d.no_deps);
        assert!(d.open);

        let Outcome::Run(alias_rm) = CargoCli::parse_from(
            ["--no-config", "rm", "--dev", "serde"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        let CargoCommand::Remove(rm) = alias_rm.value.cmd else {
            panic!("expected Remove");
        };
        assert!(rm.section.dev);
        assert_eq!(rm.dep_id, ["serde"]);

        let Outcome::Run(inst) = CargoCli::parse_from(
            ["--no-config", "install", "--list"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        let CargoCommand::Install(inst_args) = inst.value.cmd else {
            panic!("expected Install");
        };
        assert!(inst_args.list);

        let Outcome::Run(cfg) = CargoCli::parse_from(
            [
                "--no-config",
                "config",
                "get",
                "--format=json",
                "--show-origin",
                "build.jobs",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(
            cfg.value.cmd,
            CargoCommand::Config {
                action: ConfigCommand::Get {
                    format: ConfigGetFormat::Json,
                    show_origin: true,
                    merged: MergedMode::Yes,
                    key: Some("build.jobs".into()),
                }
            }
        );

        let local_err = CargoCli::parse_from(
            ["--no-config", "build", "-C", "other"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(local_err.kind(), ErrorKind::Usage);
    }

    #[test]
    fn cargo_strict_env_and_feature_uniqueness_and_len_bounds() {
        let env_err =
            CargoCli::parse_from(["--no-config", "build"], [("CARGO_TYPO_VAR", "1")]).unwrap_err();
        assert_eq!(env_err.kind(), ErrorKind::Deserialize);

        let dup = CargoCli::parse_from(
            ["--no-config", "build", "--features", "a,b,a"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(dup.kind(), ErrorKind::Validation);

        let too_many = CargoCli::parse_from(
            [
                "--no-config",
                "build",
                "--features",
                "f1,f2,f3,f4,f5,f6,f7,f8,f9",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(too_many.kind(), ErrorKind::Validation);
    }
}
