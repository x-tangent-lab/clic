//! Famous CLI example 1: `git` (2.47.0).
//! Exercises scope-local root options (`#[clic(local)]`) freeing `-c`, `-C`,
//! `-p`, `-P` for child subcommands, explicit boolean negation (`negate_short`,
//! `negate_long`), `short_alias`, multi-level subcommands, `external` catch-all
//! (`Vec<OsString>`), `last` positional (`-- <paths>`), `default_missing_value`,
//! `alias` and `hidden_alias`, `no_negate`, `discover(system, user, local)`,
//! and `meta(short_config = false, ...)`.

use std::collections::BTreeMap;
use std::ffi::OsString;

use clic::Clic;

#[derive(Debug, Default, PartialEq, Clic)]
pub struct PathspecFileOpts {
    /// Read pathspec from file
    #[clic(value_hint = "path")]
    pub pathspec_from_file: Option<clic::Path>,
    /// With --pathspec-from-file, pathspec elements are separated with NUL
    pub pathspec_file_nul: bool,
}

#[derive(Debug, Default, PartialEq, Clic)]
pub struct SequencerOpts {
    /// Resume the current sequence
    #[clic(long = "continue")]
    pub cont: bool,
    /// Skip the current commit and continue
    pub skip: bool,
    /// Cancel the sequence and restore original state
    pub abort: bool,
    /// End the sequence leaving HEAD in place
    pub quit: bool,
}

#[derive(Debug, Default, PartialEq, Clic)]
pub struct SequencerCommitOpts {
    #[clic(flatten)]
    pub sequencer: SequencerOpts,
    /// How to strip spaces and #comments from message
    pub cleanup: Option<String>,
    /// Automatically commit (negate with -n / --no-commit)
    #[clic(default = true, negate_short = 'n', negate_long = "no-commit")]
    pub commit: bool,
    /// Edit the commit message
    #[clic(short = 'e')]
    pub edit: bool,
    /// Add a Signed-off-by trailer
    #[clic(short = 's')]
    pub signoff: bool,
    /// Select mainline parent
    #[clic(short = 'm', min = 1)]
    pub mainline: Option<u32>,
    /// Update index with reused conflict resolution if possible
    pub rerere_autoupdate: bool,
    /// Merge strategy
    pub strategy: Option<String>,
    /// Option for merge strategy
    #[clic(short = 'X', default)]
    pub strategy_option: Vec<String>,
    /// GPG sign commit
    #[clic(short = 'S', default_missing_value = "default")]
    pub gpg_sign: Option<String>,
}

#[derive(Debug, Default, PartialEq, Clic)]
pub struct DiffOpts {
    /// Generate patch output (negate with -s / --no-patch)
    #[clic(
        short = 'p',
        short_alias = 'u',
        negate_short = 's',
        negate_long = "no-patch"
    )]
    pub patch: bool,
    /// Generate diffs with <n> lines of context
    #[clic(short = 'U', default_missing_value = "3")]
    pub unified: Option<u32>,
    /// Show surrounding function context
    #[clic(short = 'W')]
    pub function_context: bool,
    /// Generate diff in raw format
    pub raw: bool,
    /// Output both a patch and diff-raw format
    pub patch_with_raw: bool,
    /// Output a patch and prepend its diffstat
    pub patch_with_stat: bool,
    /// Generate diffstat
    #[clic(default_missing_value = "")]
    pub stat: Option<String>,
    /// Machine friendly numeric diffstat
    pub numstat: bool,
    /// Output only the last line of --stat
    pub shortstat: bool,
    /// Output distribution of relative amount of changes per sub-directory
    #[clic(short = 'X', default_missing_value = "")]
    pub dirstat: Option<String>,
    /// Condensed summary such as creations, renames and mode changes
    pub summary: bool,
    /// Show only names of changed files
    pub name_only: bool,
    /// Show names and status of changed files
    pub name_status: bool,
    /// Output a binary diff that can be applied
    pub binary: bool,
    /// Show full pre- and post-image object names
    pub full_index: bool,
    /// Show colored diff
    #[clic(default_missing_value = "always")]
    pub color: Option<String>,
    /// Do not munge pathnames and use NUL terminators
    #[clic(short = 'z', long = "null")]
    pub null_terminated: bool,
    /// Abbreviate object names
    #[clic(default_missing_value = "default")]
    pub abbrev: Option<String>,
    /// Source prefix instead of "a/"
    pub src_prefix: Option<String>,
    /// Destination prefix instead of "b/"
    pub dst_prefix: Option<String>,
    /// Do not show any source or destination prefix
    #[clic(no_negate)]
    pub no_prefix: bool,
    /// Break complete rewrite changes into delete and create pairs
    #[clic(short = 'B', default_missing_value = "")]
    pub break_rewrites: Option<String>,
    /// Detect renames
    #[clic(short = 'M', default_missing_value = "")]
    pub find_renames: Option<String>,
    /// Detect copies
    #[clic(short = 'C', default_missing_value = "")]
    pub find_copies: Option<String>,
    /// Use unmodified files as source to find copies
    pub find_copies_harder: bool,
    /// Enable or disable rename detection
    #[clic(default = true)]
    pub renames: bool,
    /// Continue listing file history beyond renames
    pub follow: bool,
    /// Limit rename/copy detection targets
    #[clic(short = 'l', long = "rename-limit")]
    pub rename_limit: Option<u32>,
    /// Produce the smallest possible diff
    pub minimal: bool,
    /// Ignore whitespace when comparing lines
    #[clic(short = 'w')]
    pub ignore_all_space: bool,
    /// Ignore changes in amount of whitespace
    #[clic(short = 'b')]
    pub ignore_space_change: bool,
    /// Ignore changes in whitespace at EOL
    pub ignore_space_at_eol: bool,
    /// Ignore carriage return at EOL
    pub ignore_cr_at_eol: bool,
    /// Ignore changes whose lines are all blank
    pub ignore_blank_lines: bool,
    /// Ignore changes whose lines all match regex
    #[clic(short = 'I', default)]
    pub ignore_matching_lines: Vec<String>,
    /// Generate diff using the patience algorithm
    pub patience: bool,
    /// Generate diff using the histogram algorithm
    pub histogram: bool,
    /// Choose a diff algorithm
    pub diff_algorithm: Option<String>,
    /// Show word diff
    #[clic(default_missing_value = "plain")]
    pub word_diff: Option<String>,
    /// Highlight moved lines differently
    #[clic(default_missing_value = "default")]
    pub color_moved: Option<String>,
    /// Show relative paths from subdirectory
    #[clic(default_missing_value = "")]
    pub relative: Option<String>,
    /// Treat all files as text
    #[clic(short = 'a')]
    pub text: bool,
    /// Swap two inputs, reverse the diff
    #[clic(short = 'R')]
    pub reverse: bool,
    /// Exit with 1 if there were differences
    pub exit_code: bool,
    /// Disable all diff output
    #[clic(short = 'q')]
    pub quiet: bool,
    /// Allow external diff helper
    #[clic(default = true)]
    pub ext_diff: bool,
    /// Run external text conversion filters
    #[clic(default = true)]
    pub textconv: bool,
    /// Ignore changes to submodules
    #[clic(default_missing_value = "all")]
    pub ignore_submodules: Option<String>,
}

#[derive(Debug, Default, PartialEq, Clic)]
pub struct RefFilterOpts {
    /// Print only refs that contain the commit
    pub contains: Option<String>,
    /// Print only refs that don't contain the commit
    pub no_contains: Option<String>,
    /// Print only refs that are merged
    pub merged: Option<String>,
    /// Print only refs that are not merged
    pub no_merged: Option<String>,
    /// Print only refs pointing at the object
    pub points_at: Option<String>,
    /// Field name to sort on
    pub sort: Option<String>,
    /// Format to use for output
    pub format: Option<String>,
    /// Show list in columns
    #[clic(default_missing_value = "always")]
    pub column: Option<String>,
    /// Do not output a newline after empty formatted refs
    pub omit_empty: bool,
    /// Respect format colors
    #[clic(default_missing_value = "always")]
    pub color: Option<String>,
    /// Case-insensitive sorting and filtering
    #[clic(short = 'i')]
    pub ignore_case: bool,
}

#[derive(Debug, Default, PartialEq, Clic)]
pub struct CheckoutCommonOpts {
    /// Second guess branch names
    #[clic(default = true)]
    pub guess: bool,
    /// Suppress progress reporting
    #[clic(short = 'q')]
    pub quiet: bool,
    /// Control recursive updating of submodules
    #[clic(default_missing_value = "checkout")]
    pub recurse_submodules: Option<String>,
    /// Force progress reporting
    pub progress: bool,
    /// Perform a 3-way merge with the new branch
    #[clic(short = 'm')]
    pub merge: bool,
    /// Conflict style (merge, diff3, or zdiff3)
    pub conflict: Option<String>,
    /// Detach HEAD at named commit
    #[clic(short = 'd')]
    pub detach: bool,
    /// Set branch tracking configuration
    #[clic(short = 't', default_missing_value = "direct")]
    pub track: Option<String>,
    /// Force checkout (throw away local modifications)
    #[clic(short = 'f')]
    pub force: bool,
    /// Create new unborn branch
    pub orphan: Option<String>,
    /// Update ignored files
    #[clic(default = true)]
    pub overwrite_ignore: bool,
    /// Do not check if another worktree is using this branch
    pub ignore_other_worktrees: bool,
}

#[derive(Debug, Default, PartialEq, Clic)]
pub struct FetchCommonOpts {
    /// Be more verbose
    #[clic(short = 'v', count)]
    pub verbose: u8,
    /// Be more quiet
    #[clic(short = 'q')]
    pub quiet: bool,
    /// Fetch from all remotes
    pub all: bool,
    /// Set upstream for git pull/fetch
    pub set_upstream: bool,
    /// Append to .git/FETCH_HEAD instead of overwriting
    #[clic(short = 'a')]
    pub append: bool,
    /// Path to upload pack on remote end
    pub upload_pack: Option<String>,
    /// Force overwrite of local reference
    #[clic(short = 'f')]
    pub force: bool,
    /// Number of submodules fetched in parallel
    #[clic(short = 'j', min = 1)]
    pub jobs: Option<u32>,
    /// Prune remote-tracking branches no longer on remote
    #[clic(short = 'p')]
    pub prune: bool,
    /// Control recursive fetching of submodules
    #[clic(default_missing_value = "on-demand")]
    pub recurse_submodules: Option<String>,
    /// Dry run
    pub dry_run: bool,
    /// Keep downloaded pack
    #[clic(short = 'k')]
    pub keep: bool,
    /// Force progress reporting
    pub progress: bool,
    /// Deepen history of shallow clone
    pub depth: Option<u32>,
    /// Deepen history based on time
    pub shallow_since: Option<String>,
    /// Deepen history excluding rev
    #[clic(default)]
    pub shallow_exclude: Vec<String>,
    /// Deepen history by <n> commits
    pub deepen: Option<u32>,
    /// Convert to a complete repository
    pub unshallow: bool,
    /// Accept refs that update .git/shallow
    pub update_shallow: bool,
    /// Specify fetch refmap
    #[clic(default)]
    pub refmap: Vec<String>,
    /// Option to transmit to server
    #[clic(short = 'o', default)]
    pub server_option: Vec<String>,
    /// Use IPv4 addresses only
    #[clic(short = '4')]
    pub ipv4: bool,
    /// Use IPv6 addresses only
    #[clic(short = '6')]
    pub ipv6: bool,
    /// Report that we have only objects reachable from this object
    #[clic(default)]
    pub negotiation_tip: Vec<String>,
    /// Check for forced-updates on all updated branches
    pub show_forced_updates: bool,
}

#[derive(Debug, Default, PartialEq, Clic)]
pub struct ConfigLocationOpts {
    /// Use global config file
    pub global: bool,
    /// Use system config file
    pub system: bool,
    /// Use repository config file
    pub local: bool,
    /// Use per-worktree config file
    pub worktree: bool,
    /// Use given config file
    #[clic(short = 'f', value_hint = "path")]
    pub file: Option<clic::Path>,
    /// Read config from given blob object
    pub blob: Option<String>,
}

#[derive(Debug, Default, PartialEq, Clic)]
pub struct ConfigDisplayOpts {
    /// Terminate values with NUL byte
    #[clic(short = 'z', long = "null")]
    pub null_terminated: bool,
    /// Show variable names only
    pub name_only: bool,
    /// Show origin of config
    pub show_origin: bool,
    /// Show scope of config
    pub show_scope: bool,
    /// Show config keys in addition to their values
    pub show_names: bool,
    /// Respect include directives on lookup
    pub includes: bool,
}

#[derive(Debug, Default, PartialEq, Clic)]
pub struct ConfigTypeOpts {
    /// Value is given this type
    #[clic(short = 't', long = "type")]
    pub value_type: Option<String>,
    /// Value is "true" or "false"
    #[clic(long = "bool")]
    pub as_bool: bool,
    /// Value is decimal number
    #[clic(long = "int")]
    pub as_int: bool,
    /// Value is --bool or --int
    pub bool_or_int: bool,
    /// Value is --bool or string
    pub bool_or_str: bool,
    /// Value is a path
    pub path: bool,
    /// Value is an expiry date
    pub expiry_date: bool,
}

#[derive(Debug, PartialEq, Clic)]
pub struct AddArgs {
    /// Dry run
    #[clic(short = 'n')]
    pub dry_run: bool,
    /// Be verbose
    #[clic(short = 'v')]
    pub verbose: bool,
    /// Interactive picking
    #[clic(short = 'i')]
    pub interactive: bool,
    /// Select hunks interactively
    #[clic(short = 'p')]
    pub patch: bool,
    /// Edit current diff and apply
    #[clic(short = 'e')]
    pub edit: bool,
    /// Allow adding otherwise ignored files
    #[clic(short = 'f')]
    pub force: bool,
    /// Update tracked files
    #[clic(short = 'u')]
    pub update: bool,
    /// Renormalize EOL of tracked files
    pub renormalize: bool,
    /// Record only the fact that the path will be added later
    #[clic(short = 'N')]
    pub intent_to_add: bool,
    /// Add changes from all tracked and untracked files
    #[clic(short = 'A')]
    pub all: bool,
    /// Ignore paths removed in the working tree
    pub ignore_removal: bool,
    /// Don't add, only refresh the index
    pub refresh: bool,
    /// Skip files which cannot be added because of errors
    pub ignore_errors: bool,
    /// Check if missing files are ignored in dry run
    pub ignore_missing: bool,
    /// Allow updating entries outside of the sparse-checkout cone
    pub sparse: bool,
    /// Override the executable bit of the listed files
    pub chmod: Option<String>,
    #[clic(flatten)]
    pub pathspec_file: PathspecFileOpts,
    #[clic(positional, default)]
    pub pathspecs: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct AmArgs {
    /// Run interactively
    #[clic(short = 'i')]
    pub interactive: bool,
    /// Run pre-applypatch and applypatch-msg hooks (negate with -n / --no-verify)
    #[clic(default = true, negate_short = 'n', negate_long = "no-verify")]
    pub verify: bool,
    /// Fall back on 3-way merging if needed
    #[clic(short = '3', long = "3way")]
    pub three_way: bool,
    /// Be quiet
    #[clic(short = 'q')]
    pub quiet: bool,
    /// Add a Signed-off-by trailer
    #[clic(short = 's')]
    pub signoff: bool,
    /// Recode into utf8
    #[clic(short = 'u', default = true)]
    pub utf8: bool,
    /// Pass -k flag to git-mailinfo
    #[clic(short = 'k')]
    pub keep: bool,
    /// Pass -b flag to git-mailinfo
    pub keep_non_patch: bool,
    /// Pass -m flag to git-mailinfo
    #[clic(short = 'm')]
    pub message_id: bool,
    /// Pass --keep-cr flag to git-mailsplit
    pub keep_cr: bool,
    /// Strip everything before a scissors line
    #[clic(short = 'c')]
    pub scissors: bool,
    /// Quoted-CR handling
    pub quoted_cr: Option<String>,
    /// Whitespace action passed through git-apply
    pub whitespace: Option<String>,
    /// Ignore space change
    pub ignore_space_change: bool,
    /// Ignore whitespace
    pub ignore_whitespace: bool,
    /// Prepend root directory
    pub directory: Option<clic::Path>,
    /// Exclude paths matching pattern
    #[clic(default)]
    pub exclude: Vec<String>,
    /// Include paths matching pattern
    #[clic(default)]
    pub include: Vec<String>,
    /// Ensure at least <n> lines of context match
    #[clic(short = 'C', long = "context")]
    pub context: Option<u32>,
    /// Remove <num> leading path components
    #[clic(short = 'p', long = "strip")]
    pub strip: Option<u32>,
    /// Format the patches are in
    pub patch_format: Option<String>,
    /// Leave rejected hunks in *.rej files
    pub reject: bool,
    /// Override error message on patch failure
    pub resolvemsg: Option<String>,
    /// Synonym for --continue
    #[clic(short = 'r')]
    pub resolved: bool,
    /// Show the patch being applied
    #[clic(default_missing_value = "diff")]
    pub show_current_patch: Option<String>,
    /// Try to apply current patch again
    pub retry: bool,
    /// Record empty patch as an empty commit
    pub allow_empty: bool,
    /// Set committer date to author date
    pub committer_date_is_author_date: bool,
    /// Use current timestamp for author date
    pub ignore_date: bool,
    /// Update index with reused conflict resolution
    pub rerere_autoupdate: bool,
    /// GPG-sign commits
    #[clic(short = 'S', default_missing_value = "default")]
    pub gpg_sign: Option<String>,
    /// How to handle empty patches
    pub empty: Option<String>,
    #[clic(flatten)]
    pub sequencer: SequencerOpts,
    #[clic(positional, default)]
    pub mboxes: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct ArchiveArgs {
    /// Archive format
    pub format: Option<String>,
    /// Prepend prefix to each pathname in the archive
    pub prefix: Option<String>,
    /// Add untracked file to archive
    #[clic(default)]
    pub add_file: Vec<clic::Path>,
    /// Add virtual file to archive
    #[clic(default)]
    pub add_virtual_file: Vec<String>,
    /// Write archive to this file
    #[clic(short = 'o', value_hint = "path")]
    pub output: Option<clic::Path>,
    /// Read .gitattributes in working directory
    pub worktree_attributes: bool,
    /// Report archived files on stderr
    #[clic(short = 'v')]
    pub verbose: bool,
    /// Set modification time of archive entries
    pub mtime: Option<String>,
    /// List supported archive formats
    #[clic(short = 'l')]
    pub list: bool,
    /// Retrieve archive from remote repository
    pub remote: Option<String>,
    /// Path to remote git-upload-archive command
    pub exec: Option<String>,
    #[clic(positional)]
    pub tree_ish: Option<String>,
    #[clic(positional, default)]
    pub paths: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub enum BisectAction {
    /// Start a bisect session
    Start {
        term_new: Option<String>,
        term_bad: Option<String>,
        term_old: Option<String>,
        term_good: Option<String>,
        #[clic(no_negate)]
        no_checkout: bool,
        first_parent: bool,
        #[clic(positional, default)]
        revs: Vec<String>,
        #[clic(positional, last, default)]
        paths: Vec<String>,
    },
    /// Mark revisions as bad
    Bad {
        #[clic(positional, default)]
        revs: Vec<String>,
    },
    /// Mark revisions as good
    Good {
        #[clic(positional, default)]
        revs: Vec<String>,
    },
    /// Mark revisions as new
    New {
        #[clic(positional, default)]
        revs: Vec<String>,
    },
    /// Mark revisions as old
    Old {
        #[clic(positional, default)]
        revs: Vec<String>,
    },
    /// Print terms currently in use
    Terms { term_good: bool, term_bad: bool },
    /// Reset bisect state and check out original HEAD
    Reset {
        #[clic(positional)]
        commit: Option<String>,
    },
    /// Bisect automatically by running a command
    Run {
        #[clic(positional, non_empty)]
        cmd: String,
        #[clic(positional, trailing, default)]
        args: Vec<String>,
    },
    /// Mark revisions to be skipped
    Skip {
        #[clic(positional, default)]
        revs: Vec<String>,
    },
    /// Advance to the next commit to test
    Next,
    /// Show the bisect log
    Log,
    /// Replay a bisect log file
    Replay {
        #[clic(positional, value_hint = "path")]
        logfile: clic::Path,
    },
    /// Visualize remaining suspects
    #[clic(alias = "view")]
    Visualize,
}

#[derive(Debug, PartialEq, Clic)]
pub struct BranchArgs {
    /// Show hash and subject; give twice for upstream branch
    #[clic(short = 'v', count)]
    pub verbose: u8,
    /// Suppress informational messages
    #[clic(short = 'q')]
    pub quiet: bool,
    /// Set branch tracking configuration
    #[clic(short = 't', default_missing_value = "direct")]
    pub track: Option<String>,
    /// Change the upstream info
    #[clic(short = 'u')]
    pub set_upstream_to: Option<String>,
    /// Unset the upstream info
    pub unset_upstream: bool,
    /// Act on remote-tracking branches
    #[clic(short = 'r')]
    pub remotes: bool,
    /// Use <n> digits to display object names
    #[clic(default_missing_value = "default")]
    pub abbrev: Option<String>,
    /// List both remote-tracking and local branches
    #[clic(short = 'a')]
    pub all: bool,
    /// Delete fully merged branch
    #[clic(short = 'd')]
    pub delete: bool,
    /// Delete branch even if not merged
    #[clic(short = 'D')]
    pub force_delete: bool,
    /// Move/rename a branch and its reflog
    #[clic(short = 'm')]
    pub move_branch: bool,
    /// Move/rename a branch even if target exists
    #[clic(short = 'M')]
    pub force_move: bool,
    /// Copy a branch and its reflog
    #[clic(short = 'c')]
    pub copy: bool,
    /// Copy a branch even if target exists
    #[clic(short = 'C')]
    pub force_copy: bool,
    /// List branch names
    #[clic(short = 'l')]
    pub list: bool,
    /// Show current branch name
    pub show_current: bool,
    /// Create the branch's reflog
    pub create_reflog: bool,
    /// Edit the description for the branch
    pub edit_description: bool,
    /// Force creation, move/rename, or deletion
    #[clic(short = 'f')]
    pub force: bool,
    /// Recurse through submodules
    pub recurse_submodules: bool,
    #[clic(flatten)]
    pub filter: RefFilterOpts,
    #[clic(positional, default)]
    pub args: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub enum BundleAction {
    /// Create a bundle file
    Create {
        #[clic(short = 'q')]
        quiet: bool,
        progress: bool,
        all_progress: bool,
        #[clic(long = "bundle-version")]
        format_version: Option<u8>,
        #[clic(positional, value_hint = "path")]
        file: clic::Path,
        #[clic(positional, default)]
        rev_list_args: Vec<String>,
    },
    /// Verify a bundle file
    Verify {
        #[clic(short = 'q')]
        quiet: bool,
        #[clic(positional, value_hint = "path")]
        file: clic::Path,
    },
    /// List references defined in the bundle
    ListHeads {
        #[clic(positional, value_hint = "path")]
        file: clic::Path,
        #[clic(positional, default)]
        refnames: Vec<String>,
    },
    /// Pass objects from bundle to git index-pack
    Unbundle {
        progress: bool,
        #[clic(positional, value_hint = "path")]
        file: clic::Path,
        #[clic(positional, default)]
        refnames: Vec<String>,
    },
}

#[derive(Debug, PartialEq, Clic)]
pub struct CheckoutArgs {
    /// Create and checkout a new branch
    #[clic(short = 'b')]
    pub branch: Option<String>,
    /// Create/reset and checkout a branch
    #[clic(short = 'B')]
    pub force_branch: Option<String>,
    /// Create reflog for new branch
    #[clic(short = 'l', long = "create-reflog")]
    pub create_reflog: bool,
    /// Use overlay mode
    #[clic(default = true)]
    pub overlay: bool,
    /// Checkout our version for unmerged files
    #[clic(short = '2')]
    pub ours: bool,
    /// Checkout their version for unmerged files
    #[clic(short = '3')]
    pub theirs: bool,
    /// Select hunks interactively
    #[clic(short = 'p')]
    pub patch: bool,
    /// Do not limit pathspecs to sparse entries only
    pub ignore_skip_worktree_bits: bool,
    #[clic(flatten)]
    pub common: CheckoutCommonOpts,
    #[clic(flatten)]
    pub pathspec_file: PathspecFileOpts,
    #[clic(positional)]
    pub rev: Option<String>,
    #[clic(positional, last, default)]
    pub paths: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct CherryPickArgs {
    /// Append commit name
    #[clic(short = 'x', long = "append-commit")]
    pub append_commit: bool,
    /// Allow fast-forward
    pub ff: bool,
    /// Preserve initially empty commits
    pub allow_empty: bool,
    /// Allow commits with empty messages
    pub allow_empty_message: bool,
    /// Keep redundant commits
    pub keep_redundant_commits: bool,
    /// How to handle commits that become empty
    pub empty: Option<String>,
    #[clic(flatten)]
    pub common: SequencerCommitOpts,
    #[clic(positional, default)]
    pub commits: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct CleanArgs {
    /// Do not print names of files removed
    #[clic(short = 'q')]
    pub quiet: bool,
    /// Dry run
    #[clic(short = 'n')]
    pub dry_run: bool,
    /// Force cleaning (give twice for nested repos)
    #[clic(short = 'f', count)]
    pub force: u8,
    /// Interactive cleaning
    #[clic(short = 'i')]
    pub interactive: bool,
    /// Remove whole directories
    #[clic(short = 'd', long = "directories")]
    pub directories: bool,
    /// Add pattern to ignore rules
    #[clic(short = 'e', default)]
    pub exclude: Vec<String>,
    /// Remove ignored files too
    #[clic(short = 'x', long = "remove-ignored")]
    pub remove_ignored: bool,
    /// Remove only ignored files
    #[clic(short = 'X', long = "only-ignored")]
    pub only_ignored: bool,
    #[clic(positional, default)]
    pub pathspecs: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct CloneArgs {
    /// Be more verbose
    #[clic(short = 'v')]
    pub verbose: bool,
    /// Be more quiet
    #[clic(short = 'q')]
    pub quiet: bool,
    /// Force progress reporting
    pub progress: bool,
    /// Don't clone shallow repository
    pub reject_shallow: bool,
    /// Create a checkout (negate with -n / --no-checkout)
    #[clic(default = true, negate_short = 'n', negate_long = "no-checkout")]
    pub checkout: bool,
    /// Create a bare repository
    pub bare: bool,
    /// Create a mirror repository
    pub mirror: bool,
    /// Clone from a local repository
    #[clic(short = 'l')]
    pub local: bool,
    /// Use local hardlinks when cloning locally
    #[clic(default = true)]
    pub hardlinks: bool,
    /// Setup as shared repository
    #[clic(short = 's')]
    pub shared: bool,
    /// Initialize submodules in the clone
    #[clic(alias = "recursive", default_missing_value = ".")]
    pub recurse_submodules: Option<String>,
    /// Number of submodules cloned in parallel
    #[clic(short = 'j', min = 1)]
    pub jobs: Option<u32>,
    /// Directory from which templates will be used
    #[clic(value_hint = "dir")]
    pub template: Option<clic::Path>,
    /// Reference repository
    #[clic(default)]
    pub reference: Vec<String>,
    /// Reference repository if available
    #[clic(default)]
    pub reference_if_able: Vec<String>,
    /// Use --reference only while cloning
    pub dissociate: bool,
    /// Use <name> instead of 'origin' to track upstream
    #[clic(short = 'o')]
    pub origin: Option<String>,
    /// Checkout <branch> instead of the remote's HEAD
    #[clic(short = 'b')]
    pub branch: Option<String>,
    /// Path to git-upload-pack on the remote
    #[clic(short = 'u')]
    pub upload_pack: Option<String>,
    /// Create a shallow clone of that depth
    pub depth: Option<u32>,
    /// Create a shallow clone since a specific time
    pub shallow_since: Option<String>,
    /// Deepen history excluding rev
    #[clic(default)]
    pub shallow_exclude: Vec<String>,
    /// Clone only one branch
    pub single_branch: bool,
    /// Clone tags
    #[clic(default = true)]
    pub tags: bool,
    /// Shallow cloned submodules
    pub shallow_submodules: bool,
    /// Separate git dir from working tree
    #[clic(value_hint = "dir")]
    pub separate_git_dir: Option<clic::Path>,
    /// Specify the reference format to use
    pub ref_format: Option<String>,
    /// Set config inside the new repository
    #[clic(short = 'c', default)]
    pub config: BTreeMap<String, String>,
    /// Option to transmit to server
    #[clic(default)]
    pub server_option: Vec<String>,
    /// Use IPv4 addresses only
    #[clic(short = '4')]
    pub ipv4: bool,
    /// Use IPv6 addresses only
    #[clic(short = '6')]
    pub ipv6: bool,
    /// Object filtering
    pub filter: Option<String>,
    /// Apply partial clone filters to submodules
    pub also_filter_submodules: bool,
    /// Cloned submodules use remote-tracking branch
    pub remote_submodules: bool,
    /// Initialize sparse-checkout to root files only
    pub sparse: bool,
    /// URI for downloading bundles before fetching
    pub bundle_uri: Option<String>,
    #[clic(positional, non_empty)]
    pub repository: String,
    #[clic(positional, value_hint = "dir")]
    pub directory: Option<clic::Path>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct CommitArgs {
    /// Suppress summary after successful commit
    #[clic(short = 'q')]
    pub quiet: bool,
    /// Show diff in commit message template
    #[clic(short = 'v', count)]
    pub verbose: u8,
    /// Read message from file
    #[clic(short = 'F', value_hint = "path")]
    pub file: Option<clic::Path>,
    /// Override author for commit
    pub author: Option<String>,
    /// Override date for commit
    pub date: Option<String>,
    /// Commit message
    #[clic(short = 'm', default)]
    pub message: Vec<String>,
    /// Reuse and edit message from specified commit
    #[clic(short = 'c')]
    pub reedit_message: Option<String>,
    /// Reuse message from specified commit
    #[clic(short = 'C')]
    pub reuse_message: Option<String>,
    /// Use autosquash formatted message to fixup commit
    pub fixup: Option<String>,
    /// Use autosquash formatted message to squash commit
    pub squash: Option<String>,
    /// Reset author to current user
    pub reset_author: bool,
    /// Add custom trailer(s)
    #[clic(default)]
    pub trailer: Vec<String>,
    /// Add a Signed-off-by trailer
    #[clic(short = 's')]
    pub signoff: bool,
    /// Use specified template file
    #[clic(short = 't', value_hint = "path")]
    pub template: Option<clic::Path>,
    /// Force edit of commit
    #[clic(short = 'e')]
    pub edit: bool,
    /// How to strip spaces and #comments from message
    pub cleanup: Option<String>,
    /// Include status in commit message template
    pub status: bool,
    /// GPG sign commit
    #[clic(short = 'S', default_missing_value = "default")]
    pub gpg_sign: Option<String>,
    /// Commit all changed files
    #[clic(short = 'a')]
    pub all: bool,
    /// Add specified files to index for commit
    #[clic(short = 'i')]
    pub include: bool,
    /// Interactively add files
    pub interactive: bool,
    /// Interactively add changes
    #[clic(short = 'p')]
    pub patch: bool,
    /// Commit only specified files
    #[clic(short = 'o')]
    pub only: bool,
    /// Bypass pre-commit and commit-msg hooks
    #[clic(short = 'n', no_negate)]
    pub no_verify: bool,
    /// Show what would be committed
    pub dry_run: bool,
    /// Show status concisely
    pub short: bool,
    /// Show branch information
    pub branch: bool,
    /// Compute full ahead/behind values
    pub ahead_behind: bool,
    /// Machine-readable output
    pub porcelain: bool,
    /// Show status in long format
    pub long: bool,
    /// Terminate entries with NUL
    #[clic(short = 'z', long = "null")]
    pub null_terminated: bool,
    /// Amend previous commit
    pub amend: bool,
    /// Run post-rewrite hook
    #[clic(default = true)]
    pub post_rewrite: bool,
    /// Show untracked files
    #[clic(short = 'u', default_missing_value = "all")]
    pub untracked_files: Option<String>,
    /// Allow recording an empty commit
    pub allow_empty: bool,
    /// Allow recording a commit with an empty message
    pub allow_empty_message: bool,
    #[clic(flatten)]
    pub pathspec_file: PathspecFileOpts,
    #[clic(positional, default)]
    pub pathspecs: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct ConfigListArgs {
    #[clic(flatten)]
    pub location: ConfigLocationOpts,
    #[clic(flatten)]
    pub display: ConfigDisplayOpts,
    #[clic(flatten)]
    pub types: ConfigTypeOpts,
}

#[derive(Debug, PartialEq, Clic)]
pub struct ConfigGetArgs {
    pub all: bool,
    pub regexp: bool,
    pub value: Option<String>,
    pub fixed_value: bool,
    pub url: Option<String>,
    pub default_value: Option<String>,
    #[clic(flatten)]
    pub location: ConfigLocationOpts,
    #[clic(flatten)]
    pub display: ConfigDisplayOpts,
    #[clic(flatten)]
    pub types: ConfigTypeOpts,
    #[clic(positional, non_empty)]
    pub name: String,
}

#[derive(Debug, PartialEq, Clic)]
pub struct ConfigSetArgs {
    pub all: bool,
    pub value_pattern: Option<String>,
    pub fixed_value: bool,
    pub comment: Option<String>,
    pub append: bool,
    #[clic(flatten)]
    pub location: ConfigLocationOpts,
    #[clic(flatten)]
    pub types: ConfigTypeOpts,
    #[clic(positional, non_empty)]
    pub name: String,
    #[clic(positional)]
    pub value: String,
}

#[derive(Debug, PartialEq, Clic)]
pub struct ConfigUnsetArgs {
    pub all: bool,
    pub value: Option<String>,
    pub fixed_value: bool,
    #[clic(flatten)]
    pub location: ConfigLocationOpts,
    #[clic(positional, non_empty)]
    pub name: String,
}

#[derive(Debug, PartialEq, Clic)]
pub enum ConfigAction {
    /// List all variables set in config files
    List(Box<ConfigListArgs>),
    /// Get the value for a given key
    Get(Box<ConfigGetArgs>),
    /// Set a configuration value
    Set(Box<ConfigSetArgs>),
    /// Remove a configuration key
    Unset(Box<ConfigUnsetArgs>),
    /// Rename a configuration section
    RenameSection {
        #[clic(flatten)]
        location: ConfigLocationOpts,
        #[clic(positional, non_empty)]
        old_name: String,
        #[clic(positional, non_empty)]
        new_name: String,
    },
    /// Remove a configuration section
    RemoveSection {
        #[clic(flatten)]
        location: ConfigLocationOpts,
        #[clic(positional, non_empty)]
        name: String,
    },
    /// Open an editor to modify the specified config file
    Edit {
        #[clic(flatten)]
        location: ConfigLocationOpts,
    },
}

#[derive(Debug, PartialEq, Clic)]
pub struct DescribeArgs {
    /// Find the tag that comes after the commit
    pub contains: bool,
    /// Debug search strategy on stderr
    pub debug: bool,
    /// Use any ref
    pub all: bool,
    /// Use any tag, even unannotated
    pub tags: bool,
    /// Always use long format
    pub long: bool,
    /// Only follow first parent
    pub first_parent: bool,
    /// Use <n> digits to display object names
    #[clic(default_missing_value = "default")]
    pub abbrev: Option<String>,
    /// Only output exact matches
    pub exact_match: bool,
    /// Consider <n> most recent tags
    pub candidates: Option<u32>,
    /// Only consider tags matching pattern
    #[clic(long = "match", default)]
    pub match_pattern: Vec<String>,
    /// Do not consider tags matching pattern
    #[clic(default)]
    pub exclude: Vec<String>,
    /// Show abbreviated commit object as fallback
    pub always: bool,
    /// Append mark on dirty working tree
    #[clic(default_missing_value = "-dirty")]
    pub dirty: Option<String>,
    /// Append mark on broken working tree
    #[clic(default_missing_value = "-broken")]
    pub broken: Option<String>,
    #[clic(positional, default)]
    pub commits: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct DiffArgs {
    /// View changes staged for the next commit
    #[clic(alias = "staged")]
    pub cached: bool,
    /// Compare paths outside a Git repository
    #[clic(no_negate)]
    pub no_index: bool,
    /// Use merge-base of the given commits
    pub merge_base: bool,
    /// Reorder diffs according to file
    #[clic(short = 'O', value_hint = "path")]
    pub orderfile: Option<clic::Path>,
    /// Look for differences that change occurrences of string
    #[clic(short = 'S')]
    pub pickaxe: Option<String>,
    /// Look for differences whose patch matches regex
    #[clic(short = 'G')]
    pub pickaxe_regex: Option<String>,
    /// Show all files diff when -S or -G finds a hit
    pub pickaxe_all: bool,
    #[clic(flatten)]
    pub diff: DiffOpts,
    #[clic(positional, default)]
    pub commits: Vec<String>,
    #[clic(positional, last, default)]
    pub paths: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct FetchArgs {
    /// Fetch all tags and associated objects (negate with -n / --no-tags)
    #[clic(short = 't', negate_short = 'n', negate_long = "no-tags")]
    pub tags: bool,
    /// Use atomic transaction to update references
    pub atomic: bool,
    /// Fetch from multiple remotes
    #[clic(short = 'm')]
    pub multiple: bool,
    /// Place fetched refs under refs/prefetch/
    pub prefetch: bool,
    /// Prune local tags no longer on remote
    #[clic(short = 'P')]
    pub prune_tags: bool,
    /// Machine-readable output
    pub porcelain: bool,
    /// Write fetched references to FETCH_HEAD
    #[clic(default = true)]
    pub write_fetch_head: bool,
    /// Allow updating of HEAD ref
    #[clic(short = 'u')]
    pub update_head_ok: bool,
    /// Re-fetch without negotiating common commits
    pub refetch: bool,
    /// Do not fetch a packfile; print ancestors of negotiation tips
    pub negotiate_only: bool,
    /// Object filtering
    pub filter: Option<String>,
    /// Run maintenance --auto after fetching
    #[clic(default = true)]
    pub auto_maintenance: bool,
    /// Write commit-graph after fetching
    pub write_commit_graph: bool,
    /// Accept refspecs from stdin
    pub stdin: bool,
    #[clic(flatten)]
    pub common: FetchCommonOpts,
    #[clic(positional)]
    pub repository: Option<String>,
    #[clic(positional, default)]
    pub refspecs: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct FormatPatchArgs {
    /// Use [PATCH n/m] numbering (negate with -N / --no-numbered)
    #[clic(short = 'n', negate_short = 'N', negate_long = "no-numbered")]
    pub numbered: bool,
    /// Add a Signed-off-by trailer
    #[clic(short = 's')]
    pub signoff: bool,
    /// Print patches to standard out
    pub stdout: bool,
    /// Generate a cover letter
    pub cover_letter: bool,
    /// Use simple number sequence for output file names
    pub numbered_files: bool,
    /// Suffix instead of '.patch'
    pub suffix: Option<String>,
    /// Start numbering patches at <n>
    pub start_number: Option<u32>,
    /// Mark series as Nth re-roll
    #[clic(short = 'v')]
    pub reroll_count: Option<String>,
    /// Max length of output filename
    pub filename_max_length: Option<u32>,
    /// Add RFC prefix before PATCH
    #[clic(default_missing_value = "RFC")]
    pub rfc: Option<String>,
    /// Generate cover letter from branch description
    pub cover_from_description: Option<String>,
    /// Use branch description from file
    #[clic(value_hint = "path")]
    pub description_file: Option<clic::Path>,
    /// Use [<prefix>] instead of [PATCH]
    pub subject_prefix: Option<String>,
    /// Store resulting files in directory
    #[clic(short = 'o', value_hint = "dir")]
    pub output_directory: Option<clic::Path>,
    /// Don't strip/add [PATCH]
    #[clic(short = 'k')]
    pub keep_subject: bool,
    /// Output binary diffs
    #[clic(default = true)]
    pub binary: bool,
    /// Output all-zero hash in From header
    pub zero_commit: bool,
    /// Skip patches matching upstream commits
    pub ignore_if_in_upstream: bool,
    /// Show patch format without stat
    #[clic(short = 'p', no_negate)]
    pub no_stat: bool,
    /// Add email header
    #[clic(default)]
    pub add_header: Vec<String>,
    /// Add To: header
    #[clic(default)]
    pub to: Vec<String>,
    /// Add Cc: header
    #[clic(default)]
    pub cc: Vec<String>,
    /// Set From address
    #[clic(default_missing_value = "")]
    pub from: Option<String>,
    /// Make first mail a reply to message-id
    pub in_reply_to: Option<String>,
    /// Attach the patch
    #[clic(default_missing_value = "")]
    pub attach: Option<String>,
    /// Inline the patch
    #[clic(default_missing_value = "")]
    pub inline: Option<String>,
    /// Enable message threading
    #[clic(default_missing_value = "shallow")]
    pub thread: Option<String>,
    /// Add a signature
    pub signature: Option<String>,
    /// Add prerequisite tree info to patch series
    pub base: Option<String>,
    /// Add a signature from a file
    #[clic(value_hint = "path")]
    pub signature_file: Option<clic::Path>,
    /// Don't print patch filenames
    #[clic(short = 'q')]
    pub quiet: bool,
    /// Show progress while generating patches
    pub progress: bool,
    /// Show changes against <rev> in cover letter
    pub interdiff: Option<String>,
    /// Show range-diff against <refspec>
    pub range_diff: Option<String>,
    /// Percentage by which creation is weighted
    pub creation_factor: Option<u32>,
    /// Show in-body From even if identical to header
    pub force_in_body_from: bool,
    #[clic(positional)]
    pub revision_range: Option<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct GcArgs {
    /// Suppress progress reporting
    #[clic(short = 'q')]
    pub quiet: bool,
    /// Prune unreferenced objects
    #[clic(default_missing_value = "2.weeks.ago")]
    pub prune: Option<String>,
    /// Pack unreferenced objects separately
    pub cruft: bool,
    /// Limit size of new cruft packs
    pub max_cruft_size: Option<String>,
    /// Be more thorough
    pub aggressive: bool,
    /// Enable auto-gc mode
    pub auto: bool,
    /// Perform garbage collection in background
    pub detach: bool,
    /// Force running gc
    pub force: bool,
    /// Repack all other packs except the largest pack
    pub keep_largest_pack: bool,
}

#[derive(Debug, PartialEq, Clic)]
pub struct GrepArgs {
    /// Search in index instead of working tree
    pub cached: bool,
    /// Search in git-managed contents (negate with --no-index)
    #[clic(default = true)]
    pub index: bool,
    /// Search in both tracked and untracked files
    pub untracked: bool,
    /// Ignore files specified via .gitignore
    #[clic(default = true)]
    pub exclude_standard: bool,
    /// Recursively search in each submodule
    pub recurse_submodules: bool,
    /// Show non-matching lines
    #[clic(short = 'v')]
    pub invert_match: bool,
    /// Case-insensitive matching
    #[clic(short = 'i')]
    pub ignore_case: bool,
    /// Match patterns only at word boundaries
    #[clic(short = 'w')]
    pub word_regexp: bool,
    /// Process binary files as text
    #[clic(short = 'a')]
    pub text: bool,
    /// Don't match patterns in binary files
    #[clic(short = 'I', long = "no-binary-files")]
    pub skip_binary: bool,
    /// Process binary files with textconv filters
    pub textconv: bool,
    /// Search in subdirectories
    #[clic(short = 'r', default = true)]
    pub recursive: bool,
    /// Descend at most <n> levels
    pub max_depth: Option<i32>,
    /// Extended POSIX regular expressions
    #[clic(short = 'E')]
    pub extended_regexp: bool,
    /// Basic POSIX regular expressions
    #[clic(short = 'G')]
    pub basic_regexp: bool,
    /// Interpret patterns as fixed strings
    #[clic(short = 'F')]
    pub fixed_strings: bool,
    /// Perl-compatible regular expressions
    #[clic(short = 'P')]
    pub perl_regexp: bool,
    /// Show line numbers
    #[clic(short = 'n')]
    pub line_number: bool,
    /// Show column number of first match
    pub column: bool,
    /// Show filenames (negate with --no-filename)
    #[clic(short = 'H', default = true, negate_long = "no-filename")]
    pub with_filename: bool,
    /// Show filenames relative to top directory
    pub full_name: bool,
    /// Show only filenames instead of matching lines
    #[clic(short = 'l', alias = "name-only")]
    pub files_with_matches: bool,
    /// Show only names of files without match
    #[clic(short = 'L')]
    pub files_without_match: bool,
    /// Print NUL after filenames
    #[clic(short = 'z', long = "null")]
    pub null_terminated: bool,
    /// Show only matching parts of a line
    #[clic(short = 'o')]
    pub only_matching: bool,
    /// Show number of matches instead of matching lines
    #[clic(short = 'c')]
    pub count: bool,
    /// Highlight matches
    #[clic(default_missing_value = "always")]
    pub color: Option<String>,
    /// Print empty line between matches from different files
    #[clic(long = "break")]
    pub break_files: bool,
    /// Show filename only once above matches from same file
    pub heading: bool,
    /// Context lines before and after matches
    #[clic(short = 'C')]
    pub context: Option<u32>,
    /// Context lines before matches
    #[clic(short = 'B')]
    pub before_context: Option<u32>,
    /// Context lines after matches
    #[clic(short = 'A')]
    pub after_context: Option<u32>,
    /// Number of worker threads
    pub threads: Option<u32>,
    /// Show line with function name before matches
    #[clic(short = 'p')]
    pub show_function: bool,
    /// Show surrounding function
    #[clic(short = 'W')]
    pub function_context: bool,
    /// Read patterns from file
    #[clic(short = 'f', default, value_hint = "path")]
    pub file: Vec<clic::Path>,
    /// Match pattern
    #[clic(short = 'e', default)]
    pub pattern: Vec<String>,
    /// Quiet exit status only
    #[clic(short = 'q')]
    pub quiet: bool,
    /// Show only matches from files matching all patterns
    pub all_match: bool,
    /// Show matching files in pager
    #[clic(short = 'O', default_missing_value = "")]
    pub open_files_in_pager: Option<String>,
    /// Maximum number of results per file
    #[clic(short = 'm')]
    pub max_count: Option<u32>,
    #[clic(positional, default)]
    pub args: Vec<String>,
    #[clic(positional, last, default)]
    pub paths: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct InitArgs {
    /// Directory from which templates will be used
    #[clic(value_hint = "dir")]
    pub template: Option<clic::Path>,
    /// Create a bare repository
    pub bare: bool,
    /// Specify repository sharing permissions
    #[clic(default_missing_value = "group")]
    pub shared: Option<String>,
    /// Be quiet
    #[clic(short = 'q')]
    pub quiet: bool,
    /// Separate git dir from working tree
    #[clic(value_hint = "dir")]
    pub separate_git_dir: Option<clic::Path>,
    /// Override name of the initial branch
    #[clic(short = 'b')]
    pub initial_branch: Option<String>,
    /// Hash algorithm to use
    pub object_format: Option<String>,
    /// Reference format to use
    pub ref_format: Option<String>,
    #[clic(positional, value_hint = "dir")]
    pub directory: Option<clic::Path>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct LogArgs {
    /// Limit the number of commits to output
    #[clic(short = 'n', min = 1)]
    pub max_count: Option<u32>,
    /// Print out ref names of any commits shown
    #[clic(default_missing_value = "short")]
    pub decorate: Option<String>,
    /// Only decorate refs matching pattern
    #[clic(default)]
    pub decorate_refs: Vec<String>,
    /// Do not decorate refs matching pattern
    #[clic(default)]
    pub decorate_refs_exclude: Vec<String>,
    /// Clear all previously-defined decoration filters
    pub clear_decorations: bool,
    /// Shorthand for --pretty=oneline --abbrev-commit
    pub oneline: bool,
    /// Draw a text-based graphical representation of commit history
    pub graph: bool,
    /// Pretty-print contents of commit logs
    #[clic(alias = "format")]
    pub pretty: Option<String>,
    /// Show source ref
    pub source: bool,
    /// Use mailmap file
    #[clic(alias = "mailmap")]
    pub use_mailmap: bool,
    /// Pretend as if all refs in refs/ are listed
    pub all: bool,
    /// Pretend as if all refs in refs/heads are listed
    #[clic(default_missing_value = "*")]
    pub branches: Option<String>,
    /// Pretend as if all refs in refs/tags are listed
    #[clic(default_missing_value = "*")]
    pub tags: Option<String>,
    /// Pretend as if all refs in refs/remotes are listed
    #[clic(default_missing_value = "*")]
    pub remotes: Option<String>,
    /// Limit commits to ones with author matching pattern
    #[clic(default)]
    pub author: Vec<String>,
    /// Limit commits to ones with committer matching pattern
    #[clic(default)]
    pub committer: Vec<String>,
    /// Limit commits to ones with log message matching pattern
    #[clic(default)]
    pub grep: Vec<String>,
    /// Show commits more recent than a specific date
    #[clic(alias = "after")]
    pub since: Option<String>,
    /// Show commits older than a specific date
    #[clic(alias = "before")]
    pub until: Option<String>,
    /// Print only merge commits (or --no-merges)
    pub merges: bool,
    /// Follow only the first parent commit upon seeing a merge
    pub first_parent: bool,
    /// Trace evolution of line range in file
    #[clic(short = 'L', default)]
    pub line_range: Vec<String>,
    /// Look for differences changing occurrences of string
    #[clic(short = 'S')]
    pub pickaxe: Option<String>,
    /// Look for differences whose patch matches regex
    #[clic(short = 'G')]
    pub pickaxe_regex: Option<String>,
    #[clic(flatten)]
    pub diff: DiffOpts,
    #[clic(positional, default)]
    pub revs: Vec<String>,
    #[clic(positional, last, default)]
    pub paths: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub enum MaintenanceAction {
    /// Run one or more maintenance tasks
    Run {
        auto: bool,
        schedule: Option<String>,
        #[clic(short = 'q')]
        quiet: bool,
        #[clic(default)]
        task: Vec<String>,
    },
    /// Start scheduled background maintenance
    Start { scheduler: Option<String> },
    /// Halt scheduled background maintenance
    Stop,
    /// Register current repository for background maintenance
    Register {
        #[clic(value_hint = "path")]
        config_file: Option<clic::Path>,
    },
    /// Unregister current repository from background maintenance
    Unregister {
        #[clic(value_hint = "path")]
        config_file: Option<clic::Path>,
        force: bool,
    },
}

#[derive(Debug, PartialEq, Clic)]
pub struct MergeArgs {
    /// Show a diffstat at the end of the merge (negate with -n / --no-stat)
    #[clic(alias = "summary", default = true, negate_short = 'n')]
    pub stat: bool,
    /// Add entries from shortlog to merge commit message
    #[clic(default_missing_value = "20")]
    pub log: Option<u32>,
    /// Create a single commit instead of doing a merge
    pub squash: bool,
    /// Perform a commit if the merge succeeds
    #[clic(default = true)]
    pub commit: bool,
    /// Edit message before committing
    #[clic(short = 'e')]
    pub edit: bool,
    /// How to strip spaces and #comments from message
    pub cleanup: Option<String>,
    /// Allow fast-forward
    #[clic(default = true)]
    pub ff: bool,
    /// Abort if fast-forward is not possible
    pub ff_only: bool,
    /// Update index with reused conflict resolution
    pub rerere_autoupdate: bool,
    /// Verify that the named commit has a valid GPG signature
    pub verify_signatures: bool,
    /// Merge strategy to use
    #[clic(short = 's')]
    pub strategy: Option<String>,
    /// Option for selected merge strategy
    #[clic(short = 'X', default)]
    pub strategy_option: Vec<String>,
    /// Merge commit message
    #[clic(short = 'm')]
    pub message: Option<String>,
    /// Read message from file
    #[clic(short = 'F', value_hint = "path")]
    pub file: Option<clic::Path>,
    /// Use <name> instead of the real target
    pub into_name: Option<String>,
    /// Be more verbose
    #[clic(short = 'v')]
    pub verbose: bool,
    /// Be more quiet
    #[clic(short = 'q')]
    pub quiet: bool,
    /// Abort current in-progress merge
    pub abort: bool,
    /// Abort but leave index and working tree alone
    pub quit: bool,
    /// Continue current in-progress merge
    #[clic(long = "continue")]
    pub cont: bool,
    /// Allow merging unrelated histories
    pub allow_unrelated_histories: bool,
    /// Force progress reporting
    pub progress: bool,
    /// GPG sign commit
    #[clic(short = 'S', default_missing_value = "default")]
    pub gpg_sign: Option<String>,
    /// Automatically stash/pop before and after
    pub autostash: bool,
    /// Update ignored files
    #[clic(default = true)]
    pub overwrite_ignore: bool,
    /// Add a Signed-off-by trailer
    pub signoff: bool,
    /// Run pre-merge-commit and commit-msg hooks
    #[clic(default = true)]
    pub verify: bool,
    #[clic(positional, default)]
    pub commits: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct MvArgs {
    /// Be verbose
    #[clic(short = 'v')]
    pub verbose: bool,
    /// Dry run
    #[clic(short = 'n')]
    pub dry_run: bool,
    /// Force move/rename even if target exists
    #[clic(short = 'f')]
    pub force: bool,
    /// Skip move/rename errors
    #[clic(short = 'k', long = "skip-errors")]
    pub skip_errors: bool,
    /// Allow updating entries outside of sparse-checkout cone
    pub sparse: bool,
    #[clic(positional, non_empty)]
    pub paths: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub enum NotesAction {
    /// List notes objects
    List {
        #[clic(positional)]
        object: Option<String>,
    },
    /// Add notes for a given object
    Add {
        #[clic(short = 'f')]
        force: bool,
        allow_empty: bool,
        #[clic(short = 'm', default)]
        message: Vec<String>,
        #[clic(short = 'F', value_hint = "path")]
        file: Option<clic::Path>,
        #[clic(short = 'c')]
        reedit_message: Option<String>,
        #[clic(short = 'C')]
        reuse_message: Option<String>,
        #[clic(positional)]
        object: Option<String>,
    },
    /// Copy notes from one object to another
    Copy {
        #[clic(short = 'f')]
        force: bool,
        #[clic(positional, non_empty)]
        from_object: String,
        #[clic(positional, non_empty)]
        to_object: String,
    },
    /// Append to notes of an existing object
    Append {
        allow_empty: bool,
        #[clic(short = 'm', default)]
        message: Vec<String>,
        #[clic(short = 'F', value_hint = "path")]
        file: Option<clic::Path>,
        #[clic(positional)]
        object: Option<String>,
    },
    /// Edit notes for a given object
    Edit {
        allow_empty: bool,
        #[clic(positional)]
        object: Option<String>,
    },
    /// Show notes for a given object
    Show {
        #[clic(positional)]
        object: Option<String>,
    },
    /// Merge given notes ref into current notes ref
    Merge {
        #[clic(short = 'v')]
        verbose: bool,
        #[clic(short = 'q')]
        quiet: bool,
        #[clic(short = 's')]
        strategy: Option<String>,
        commit: bool,
        abort: bool,
        #[clic(positional)]
        notes_ref: Option<String>,
    },
    /// Remove notes for given objects
    Remove {
        #[clic(positional, default)]
        objects: Vec<String>,
    },
    /// Remove notes for non-existing objects
    Prune {
        #[clic(short = 'n')]
        dry_run: bool,
        #[clic(short = 'v')]
        verbose: bool,
    },
    /// Print the current notes ref
    GetRef,
}

#[derive(Debug, PartialEq, Clic)]
pub struct NotesArgs {
    /// Use notes from <notes-ref>
    #[clic(long = "ref")]
    pub notes_ref: Option<String>,
    #[clic(subcommand)]
    pub action: Option<NotesAction>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct PullArgs {
    /// Incorporate changes by rebasing rather than merging
    #[clic(short = 'r', default_missing_value = "true")]
    pub rebase: Option<String>,
    /// Show a diffstat at the end of the merge (negate with -n / --no-stat)
    #[clic(default = true, negate_short = 'n')]
    pub stat: bool,
    /// Add entries from shortlog to merge commit message
    #[clic(default_missing_value = "20")]
    pub log: Option<u32>,
    /// Add a Signed-off-by trailer
    pub signoff: bool,
    /// Create a single commit instead of doing a merge
    pub squash: bool,
    /// Perform a commit if the merge succeeds
    #[clic(default = true)]
    pub commit: bool,
    /// Edit message before committing
    pub edit: bool,
    /// How to strip spaces and #comments from message
    pub cleanup: Option<String>,
    /// Allow fast-forward
    #[clic(default = true)]
    pub ff: bool,
    /// Abort if fast-forward is not possible
    pub ff_only: bool,
    /// Control use of pre-merge-commit and commit-msg hooks
    #[clic(default = true)]
    pub verify: bool,
    /// Verify commit GPG signature
    pub verify_signatures: bool,
    /// Automatically stash/pop before and after
    pub autostash: bool,
    /// Merge strategy to use
    #[clic(short = 's')]
    pub strategy: Option<String>,
    /// Option for selected merge strategy
    #[clic(short = 'X', default)]
    pub strategy_option: Vec<String>,
    /// GPG sign commit
    #[clic(short = 'S', default_missing_value = "default")]
    pub gpg_sign: Option<String>,
    /// Allow merging unrelated histories
    pub allow_unrelated_histories: bool,
    /// Fetch all tags and associated objects
    #[clic(short = 't')]
    pub tags: bool,
    #[clic(flatten)]
    pub fetch: FetchCommonOpts,
    #[clic(positional)]
    pub repository: Option<String>,
    #[clic(positional, default)]
    pub refspecs: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct PushArgs {
    /// Be more verbose
    #[clic(short = 'v')]
    pub verbose: bool,
    /// Be more quiet
    #[clic(short = 'q')]
    pub quiet: bool,
    /// Repository
    pub repo: Option<String>,
    /// Push all branches
    #[clic(alias = "branches")]
    pub all: bool,
    /// Mirror all refs
    pub mirror: bool,
    /// Delete refs
    #[clic(short = 'd')]
    pub delete: bool,
    /// Push tags
    pub tags: bool,
    /// Dry run
    #[clic(short = 'n')]
    pub dry_run: bool,
    /// Machine-readable output
    pub porcelain: bool,
    /// Force updates
    #[clic(short = 'f')]
    pub force: bool,
    /// Require old value of ref to be at this value
    #[clic(default_missing_value = "")]
    pub force_with_lease: Option<String>,
    /// Require remote updates to be integrated locally
    pub force_if_includes: bool,
    /// Control recursive pushing of submodules
    pub recurse_submodules: Option<String>,
    /// Use thin pack
    #[clic(default = true)]
    pub thin: bool,
    /// Receive pack program
    #[clic(alias = "exec")]
    pub receive_pack: Option<String>,
    /// Set upstream for git pull/status
    #[clic(short = 'u')]
    pub set_upstream: bool,
    /// Force progress reporting
    pub progress: bool,
    /// Prune locally removed refs
    pub prune: bool,
    /// Run pre-push hook
    #[clic(default = true)]
    pub verify: bool,
    /// Push missing but relevant tags
    pub follow_tags: bool,
    /// GPG sign the push
    #[clic(default_missing_value = "yes")]
    pub signed: Option<String>,
    /// Request atomic transaction on remote side
    pub atomic: bool,
    /// Option to transmit to server
    #[clic(short = 'o', default)]
    pub push_option: Vec<String>,
    /// Use IPv4 addresses only
    #[clic(short = '4')]
    pub ipv4: bool,
    /// Use IPv6 addresses only
    #[clic(short = '6')]
    pub ipv6: bool,
    #[clic(positional)]
    pub repository: Option<String>,
    #[clic(positional, default)]
    pub refspecs: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct RangeDiffArgs {
    /// Percentage by which creation is weighted
    pub creation_factor: Option<u32>,
    /// Use dual color output
    #[clic(default = true)]
    pub dual_color: bool,
    /// Passed to git log
    #[clic(default_missing_value = "")]
    pub notes: Option<String>,
    /// Only emit output related to first range
    pub left_only: bool,
    /// Only emit output related to second range
    pub right_only: bool,
    #[clic(flatten)]
    pub diff: DiffOpts,
    #[clic(positional, default)]
    pub ranges: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct RebaseArgs {
    /// Rebase onto given branch instead of upstream
    pub onto: Option<String>,
    /// Use merge-base of upstream and branch as base
    pub keep_base: bool,
    /// Run pre-rebase hook
    #[clic(default = true)]
    pub verify: bool,
    /// Be quiet
    #[clic(short = 'q')]
    pub quiet: bool,
    /// Display a diffstat of what changed upstream
    #[clic(short = 'v')]
    pub verbose: bool,
    /// Show diffstat (negate with -n / --no-stat)
    #[clic(default = true, negate_short = 'n')]
    pub stat: bool,
    /// Add a Signed-off-by trailer to each commit
    pub signoff: bool,
    /// Make committer date match author date
    pub committer_date_is_author_date: bool,
    /// Ignore author date and use current date
    pub reset_author_date: bool,
    /// Context lines passed to git apply
    #[clic(short = 'C', long = "context")]
    pub context: Option<u32>,
    /// Ignore changes in whitespace
    pub ignore_whitespace: bool,
    /// Whitespace action passed to git apply
    pub whitespace: Option<String>,
    /// Cherry-pick all commits even if unchanged
    #[clic(short = 'f')]
    pub force_rebase: bool,
    /// Fast-forward when possible
    #[clic(default = true)]
    pub ff: bool,
    /// Edit todo list during an interactive rebase
    pub edit_todo: bool,
    /// Show current patch being applied or merged
    pub show_current_patch: bool,
    /// Use apply strategies to rebase
    pub apply: bool,
    /// Use merging strategies to rebase
    #[clic(short = 'm')]
    pub merge: bool,
    /// Let user edit the list of commits to rebase
    #[clic(short = 'i')]
    pub interactive: bool,
    /// Update index with reused conflict resolution
    pub rerere_autoupdate: bool,
    /// How to handle commits that become empty
    pub empty: Option<String>,
    /// Move squash!/fixup! commits automatically under -i
    pub autosquash: bool,
    /// Update branches pointing to rebased commits
    pub update_refs: bool,
    /// GPG-sign commits
    #[clic(short = 'S', default_missing_value = "default")]
    pub gpg_sign: Option<String>,
    /// Automatically stash/pop before and after
    pub autostash: bool,
    /// Add exec lines after each commit of editable list
    #[clic(short = 'x', default)]
    pub exec: Vec<String>,
    /// Try to rebase merges instead of skipping them
    #[clic(short = 'r', default_missing_value = "")]
    pub rebase_merges: Option<String>,
    /// Use merge-base --fork-point to refine upstream
    pub fork_point: bool,
    /// Use given merge strategy
    #[clic(short = 's')]
    pub strategy: Option<String>,
    /// Strategy option
    #[clic(short = 'X', default)]
    pub strategy_option: Vec<String>,
    /// Rebase all reachable commits up to root(s)
    pub root: bool,
    /// Automatically reschedule any exec that fails
    pub reschedule_failed_exec: bool,
    /// Apply all changes even if already present upstream
    pub reapply_cherry_picks: bool,
    #[clic(flatten)]
    pub sequencer: SequencerOpts,
    #[clic(positional)]
    pub upstream: Option<String>,
    #[clic(positional)]
    pub branch: Option<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub enum ReflogAction {
    /// Show the log of the reference
    Show {
        #[clic(positional)]
        target: Option<String>,
    },
    /// List refs with reflogs
    List,
    /// Prune older reflog entries
    Expire {
        expire: Option<String>,
        expire_unreachable: Option<String>,
        rewrite: bool,
        updateref: bool,
        stale_fix: bool,
        #[clic(short = 'n')]
        dry_run: bool,
        verbose: bool,
        all: bool,
        single_worktree: bool,
        #[clic(positional, default)]
        refs: Vec<String>,
    },
    /// Delete single entries from the reflog
    Delete {
        rewrite: bool,
        updateref: bool,
        #[clic(short = 'n')]
        dry_run: bool,
        verbose: bool,
        #[clic(positional, non_empty)]
        entries: Vec<String>,
    },
    /// Check whether a ref has a reflog
    Exists {
        #[clic(positional, non_empty)]
        target: String,
    },
}

#[derive(Debug, PartialEq, Clic)]
pub enum RemoteAction {
    /// Add a named remote
    Add {
        #[clic(short = 't', default)]
        track: Vec<String>,
        #[clic(short = 'm')]
        master: Option<String>,
        #[clic(short = 'f')]
        fetch: bool,
        tags: bool,
        mirror: Option<String>,
        #[clic(positional, non_empty)]
        name: String,
        #[clic(positional, non_empty)]
        url: String,
    },
    /// Remove a named remote
    #[clic(alias = "rm")]
    Remove {
        #[clic(positional, non_empty)]
        name: String,
    },
    /// Rename a remote
    Rename {
        progress: bool,
        #[clic(positional, non_empty)]
        old: String,
        #[clic(positional, non_empty)]
        new: String,
    },
    /// Set or delete default branch for a remote
    SetHead {
        #[clic(short = 'a')]
        auto: bool,
        #[clic(short = 'd')]
        delete: bool,
        #[clic(positional, non_empty)]
        name: String,
        #[clic(positional)]
        branch: Option<String>,
    },
    /// Change list of branches tracked by the named remote
    SetBranches {
        add: bool,
        #[clic(positional, non_empty)]
        name: String,
        #[clic(positional, non_empty)]
        branches: Vec<String>,
    },
    /// Retrieve URLs for a remote
    GetUrl {
        push: bool,
        all: bool,
        #[clic(positional, non_empty)]
        name: String,
    },
    /// Change URLs for a remote
    SetUrl {
        push: bool,
        add: bool,
        delete: bool,
        #[clic(positional, non_empty)]
        name: String,
        #[clic(positional, non_empty)]
        newurl: String,
        #[clic(positional)]
        oldurl: Option<String>,
    },
    /// Give information about a remote
    Show {
        #[clic(short = 'n', long = "no-query")]
        no_query: bool,
        #[clic(positional, default)]
        names: Vec<String>,
    },
    /// Delete stale references associated with a remote
    Prune {
        #[clic(short = 'n')]
        dry_run: bool,
        #[clic(positional, non_empty)]
        names: Vec<String>,
    },
    /// Fetch updates for remotes or remote groups
    Update {
        #[clic(short = 'p')]
        prune: bool,
        #[clic(positional, default)]
        groups: Vec<String>,
    },
}

#[derive(Debug, PartialEq, Clic)]
pub struct RemoteArgs {
    /// Be verbose; placed before a subcommand
    #[clic(short = 'v', local)]
    pub verbose: bool,
    #[clic(subcommand)]
    pub action: Option<RemoteAction>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct RepackArgs {
    /// Pack everything in a single pack
    #[clic(short = 'a', long = "all")]
    pub all: bool,
    /// Same as -a, and turn unreachable objects loose
    #[clic(short = 'A', long = "all-loose")]
    pub all_loose: bool,
    /// Pack unreachable cruft objects separately
    pub cruft: bool,
    /// With --cruft, expire objects older than this
    pub cruft_expiration: Option<String>,
    /// Limit size of new cruft packs
    pub max_cruft_size: Option<String>,
    /// Remove redundant packs
    #[clic(short = 'd', long = "delete-redundant")]
    pub delete_redundant: bool,
    /// Pass --no-reuse-delta to git-pack-objects
    #[clic(short = 'f', long = "no-reuse-delta")]
    pub no_reuse_delta: bool,
    /// Pass --no-reuse-object to git-pack-objects
    #[clic(short = 'F', long = "no-reuse-object")]
    pub no_reuse_object: bool,
    /// Do not run git-update-server-info
    #[clic(short = 'n', long = "no-update-server-info")]
    pub no_update_server_info: bool,
    /// Be quiet
    #[clic(short = 'q')]
    pub quiet: bool,
    /// Pass --local to git-pack-objects
    #[clic(short = 'l')]
    pub local: bool,
    /// Write bitmap index
    #[clic(short = 'b')]
    pub write_bitmap_index: bool,
    /// Pass --delta-islands to git-pack-objects
    #[clic(short = 'i')]
    pub delta_islands: bool,
    /// With -A, do not loosen objects older than this
    pub unpack_unreachable: Option<String>,
    /// With -a, repack unreachable objects
    #[clic(short = 'k')]
    pub keep_unreachable: bool,
    /// Window size for delta compression
    pub window: Option<u32>,
    /// Limit window memory size
    pub window_memory: Option<String>,
    /// Maximum delta depth
    pub depth: Option<u32>,
    /// Maximum number of threads
    pub threads: Option<u32>,
    /// Maximum size of each packfile
    pub max_pack_size: Option<String>,
    /// Object filtering
    pub filter: Option<String>,
    /// Repack objects in packs marked with .keep
    pub pack_kept_objects: bool,
    /// Do not repack this pack
    #[clic(default)]
    pub keep_pack: Vec<String>,
    /// Geometric progression factor
    #[clic(short = 'g')]
    pub geometric: Option<u32>,
    /// Write a multi-pack index
    #[clic(short = 'm')]
    pub write_midx: bool,
    /// Pack prefix for pruned objects
    #[clic(value_hint = "dir")]
    pub expire_to: Option<clic::Path>,
    /// Pack prefix for filtered out objects
    #[clic(value_hint = "dir")]
    pub filter_to: Option<clic::Path>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct ReplaceArgs {
    /// List replace refs
    #[clic(short = 'l')]
    pub list: bool,
    /// Delete replace refs
    #[clic(short = 'd')]
    pub delete: bool,
    /// Edit existing object
    #[clic(short = 'e')]
    pub edit: bool,
    /// Change a commit's parents
    #[clic(short = 'g')]
    pub graft: bool,
    /// Convert existing graft file
    pub convert_graft_file: bool,
    /// Replace the ref if it exists
    #[clic(short = 'f')]
    pub force: bool,
    /// Do not pretty-print contents for --edit
    pub raw: bool,
    /// Format to use
    pub format: Option<String>,
    #[clic(positional, default)]
    pub args: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct ResetArgs {
    /// Be quiet, only report errors
    #[clic(short = 'q')]
    pub quiet: bool,
    /// Refresh the index after reset
    #[clic(default = true)]
    pub refresh: bool,
    /// Reset HEAD and index
    pub mixed: bool,
    /// Reset only HEAD
    pub soft: bool,
    /// Reset HEAD, index and working tree
    pub hard: bool,
    /// Reset HEAD, index and working tree while keeping local modifications
    pub merge: bool,
    /// Reset HEAD but keep local changes
    pub keep: bool,
    /// Control recursive updating of submodules
    #[clic(default_missing_value = "reset")]
    pub recurse_submodules: Option<String>,
    /// Select hunks interactively
    #[clic(short = 'p')]
    pub patch: bool,
    /// Record only that removed paths will be added later
    #[clic(short = 'N')]
    pub intent_to_add: bool,
    #[clic(flatten)]
    pub pathspec_file: PathspecFileOpts,
    #[clic(positional)]
    pub commit: Option<String>,
    #[clic(positional, last, default)]
    pub paths: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct RestoreArgs {
    /// Which tree-ish to checkout from
    #[clic(short = 's')]
    pub source: Option<String>,
    /// Restore the index
    #[clic(short = 'S')]
    pub staged: bool,
    /// Restore the working tree
    #[clic(short = 'W')]
    pub worktree: bool,
    /// Ignore unmerged entries
    pub ignore_unmerged: bool,
    /// Use overlay mode
    pub overlay: bool,
    /// Suppress progress reporting
    #[clic(short = 'q')]
    pub quiet: bool,
    /// Control recursive updating of submodules
    #[clic(default_missing_value = "checkout")]
    pub recurse_submodules: Option<String>,
    /// Force progress reporting
    pub progress: bool,
    /// Perform a 3-way merge
    #[clic(short = 'm')]
    pub merge: bool,
    /// Conflict style
    pub conflict: Option<String>,
    /// Checkout our version for unmerged files
    #[clic(short = '2')]
    pub ours: bool,
    /// Checkout their version for unmerged files
    #[clic(short = '3')]
    pub theirs: bool,
    /// Select hunks interactively
    #[clic(short = 'p')]
    pub patch: bool,
    /// Do not limit pathspecs to sparse entries only
    pub ignore_skip_worktree_bits: bool,
    #[clic(flatten)]
    pub pathspec_file: PathspecFileOpts,
    #[clic(positional, default)]
    pub paths: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct RevertArgs {
    /// Use the 'reference' format to refer to commits
    pub reference: bool,
    #[clic(flatten)]
    pub common: SequencerCommitOpts,
    #[clic(positional, default)]
    pub commits: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct RmArgs {
    /// Dry run
    #[clic(short = 'n')]
    pub dry_run: bool,
    /// Do not list removed files
    #[clic(short = 'q')]
    pub quiet: bool,
    /// Only remove from the index
    pub cached: bool,
    /// Override the up-to-date check
    #[clic(short = 'f')]
    pub force: bool,
    /// Allow recursive removal
    #[clic(short = 'r', long = "recursive")]
    pub recursive: bool,
    /// Exit with zero status even if nothing matched
    pub ignore_unmatch: bool,
    /// Allow updating entries outside of sparse-checkout cone
    pub sparse: bool,
    #[clic(flatten)]
    pub pathspec_file: PathspecFileOpts,
    #[clic(positional, default)]
    pub pathspecs: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct ShortlogArgs {
    /// Group by committer rather than author
    #[clic(short = 'c')]
    pub committer: bool,
    /// Sort output according to number of commits per author
    #[clic(short = 'n')]
    pub numbered: bool,
    /// Suppress commit descriptions, only provide commit count
    #[clic(short = 's')]
    pub summary: bool,
    /// Show email address of each author
    #[clic(short = 'e')]
    pub email: bool,
    /// Linewrap output
    #[clic(short = 'w', long = "wrap", default_missing_value = "76")]
    pub wrap: Option<String>,
    /// Group by field
    #[clic(default)]
    pub group: Vec<String>,
    #[clic(positional, default)]
    pub revs: Vec<String>,
    #[clic(positional, last, default)]
    pub paths: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct ShowArgs {
    /// Show source ref
    pub source: bool,
    /// Use mailmap file
    #[clic(alias = "mailmap")]
    pub use_mailmap: bool,
    /// Decorate options
    #[clic(default_missing_value = "short")]
    pub decorate: Option<String>,
    /// Pretty-print format
    #[clic(alias = "format")]
    pub pretty: Option<String>,
    /// Shorthand for --pretty=oneline --abbrev-commit
    pub oneline: bool,
    #[clic(flatten)]
    pub diff: DiffOpts,
    #[clic(positional, default)]
    pub objects: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub enum SparseCheckoutAction {
    /// Initialize sparse-checkout
    Init { cone: bool, sparse_index: bool },
    /// Describe directories or patterns in sparse-checkout file
    List,
    /// Write list of directories/patterns to sparse-checkout file
    Set {
        cone: bool,
        stdin: bool,
        skip_checks: bool,
        #[clic(positional, default)]
        patterns: Vec<String>,
    },
    /// Update sparse-checkout file to include additional patterns
    Add {
        stdin: bool,
        skip_checks: bool,
        #[clic(positional, default)]
        patterns: Vec<String>,
    },
    /// Reapply sparsity pattern rules to working directory
    Reapply { cone: bool, sparse_index: bool },
    /// Disable sparse-checkout and restore full working tree
    Disable,
    /// Check whether paths match sparse-checkout rules
    CheckRules {
        #[clic(short = 'z', long = "null")]
        null_terminated: bool,
        cone: bool,
        #[clic(value_hint = "path")]
        rules_file: Option<clic::Path>,
    },
}

#[derive(Debug, PartialEq, Clic)]
pub struct StashPushArgs {
    /// Select hunks interactively
    #[clic(short = 'p')]
    pub patch: bool,
    /// Stash only changes currently added to the index
    #[clic(short = 'S')]
    pub staged: bool,
    /// Keep changes already added to the index intact
    #[clic(short = 'k')]
    pub keep_index: bool,
    /// Be quiet
    #[clic(short = 'q')]
    pub quiet: bool,
    /// Include untracked files
    #[clic(short = 'u')]
    pub include_untracked: bool,
    /// Include untracked and ignored files
    #[clic(short = 'a')]
    pub all: bool,
    /// Stash message
    #[clic(short = 'm')]
    pub message: Option<String>,
    #[clic(flatten)]
    pub pathspec_file: PathspecFileOpts,
    #[clic(positional, default)]
    pub pathspecs: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub enum StashAction {
    /// Save local modifications to a new stash entry
    Push(Box<StashPushArgs>),
    /// Remove a single stashed state and apply it on top of working tree
    Pop {
        index: bool,
        #[clic(short = 'q')]
        quiet: bool,
        #[clic(positional)]
        stash: Option<String>,
    },
    /// Apply a stashed state without removing it from stash list
    Apply {
        index: bool,
        #[clic(short = 'q')]
        quiet: bool,
        #[clic(positional)]
        stash: Option<String>,
    },
    /// List stash entries
    List {
        #[clic(positional, default)]
        log_options: Vec<String>,
    },
    /// Show changes recorded in the stash entry
    Show {
        #[clic(short = 'u')]
        include_untracked: bool,
        only_untracked: bool,
        #[clic(short = 'p')]
        patch: bool,
        stat: bool,
        #[clic(positional)]
        stash: Option<String>,
    },
    /// Remove a single stash entry
    Drop {
        #[clic(short = 'q')]
        quiet: bool,
        #[clic(positional)]
        stash: Option<String>,
    },
    /// Remove all stash entries
    Clear,
    /// Create and check out a new branch starting from the stashed commit
    Branch {
        #[clic(positional, non_empty)]
        branchname: String,
        #[clic(positional)]
        stash: Option<String>,
    },
    /// Legacy form of stash push
    Save {
        #[clic(short = 'p')]
        patch: bool,
        #[clic(short = 'S')]
        staged: bool,
        #[clic(short = 'k')]
        keep_index: bool,
        #[clic(short = 'q')]
        quiet: bool,
        #[clic(short = 'u')]
        include_untracked: bool,
        #[clic(short = 'a')]
        all: bool,
        #[clic(positional)]
        message: Option<String>,
    },
    /// Create a stash entry without storing it in ref namespace
    Create {
        #[clic(positional)]
        message: Option<String>,
    },
    /// Store a given stash commit in stash ref
    Store {
        #[clic(short = 'm')]
        message: Option<String>,
        #[clic(short = 'q')]
        quiet: bool,
        #[clic(positional, non_empty)]
        commit: String,
    },
}

#[derive(Debug, PartialEq, Clic)]
pub struct StatusArgs {
    /// Be verbose
    #[clic(short = 'v', count)]
    pub verbose: u8,
    /// Show status concisely
    #[clic(short = 's')]
    pub short: bool,
    /// Show branch information
    #[clic(short = 'b')]
    pub branch: bool,
    /// Show stash information
    pub show_stash: bool,
    /// Compute full ahead/behind values
    pub ahead_behind: bool,
    /// Machine-readable output
    #[clic(default_missing_value = "v1")]
    pub porcelain: Option<String>,
    /// Show status in long format
    pub long: bool,
    /// Terminate entries with NUL
    #[clic(short = 'z', long = "null")]
    pub null_terminated: bool,
    /// Show untracked files
    #[clic(short = 'u', default_missing_value = "all")]
    pub untracked_files: Option<String>,
    /// Show ignored files
    #[clic(default_missing_value = "traditional")]
    pub ignored: Option<String>,
    /// Ignore changes to submodules
    #[clic(default_missing_value = "all")]
    pub ignore_submodules: Option<String>,
    /// List untracked files in columns
    #[clic(default_missing_value = "always")]
    pub column: Option<String>,
    /// Detect renames
    #[clic(default = true)]
    pub renames: bool,
    /// Detect renames with optional similarity index
    #[clic(short = 'M', default_missing_value = "")]
    pub find_renames: Option<String>,
    #[clic(positional, default)]
    pub pathspecs: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub enum SubmoduleAction {
    /// Add a repository as a submodule
    Add {
        #[clic(short = 'b')]
        branch: Option<String>,
        #[clic(short = 'f')]
        force: bool,
        name: Option<String>,
        reference: Option<String>,
        depth: Option<u32>,
        #[clic(positional, non_empty)]
        repository: String,
        #[clic(positional)]
        path: Option<clic::Path>,
    },
    /// Show status of submodules
    Status {
        cached: bool,
        recursive: bool,
        #[clic(positional, default)]
        paths: Vec<String>,
    },
    /// Initialize submodules recorded in index
    Init {
        #[clic(positional, default)]
        paths: Vec<String>,
    },
    /// Unregister submodules
    Deinit {
        #[clic(short = 'f')]
        force: bool,
        all: bool,
        #[clic(positional, default)]
        paths: Vec<String>,
    },
    /// Update registered submodules
    Update {
        init: bool,
        remote: bool,
        #[clic(short = 'N', no_negate)]
        no_fetch: bool,
        #[clic(short = 'f')]
        force: bool,
        checkout: bool,
        merge: bool,
        rebase: bool,
        recommend_shallow: bool,
        reference: Option<String>,
        recursive: bool,
        single_branch: bool,
        filter: Option<String>,
        #[clic(positional, default)]
        paths: Vec<String>,
    },
    /// Set default remote tracking branch for submodule
    SetBranch {
        default: bool,
        #[clic(short = 'b')]
        branch: Option<String>,
        #[clic(positional, non_empty)]
        path: String,
    },
    /// Set URL of specified submodule
    SetUrl {
        #[clic(positional, non_empty)]
        path: String,
        #[clic(positional, non_empty)]
        newurl: String,
    },
    /// Show commit summary between given commit and working tree
    Summary {
        cached: bool,
        files: bool,
        summary_limit: Option<u32>,
        #[clic(positional)]
        commit: Option<String>,
        #[clic(positional, last, default)]
        paths: Vec<String>,
    },
    /// Evaluate shell command in each checked out submodule
    Foreach {
        recursive: bool,
        #[clic(positional, non_empty)]
        command: String,
    },
    /// Synchronize submodules' remote URL configuration
    Sync {
        recursive: bool,
        #[clic(positional, default)]
        paths: Vec<String>,
    },
    /// Embed submodule git directories into superproject
    Absorbgitdirs {
        #[clic(positional, default)]
        paths: Vec<String>,
    },
}

#[derive(Debug, PartialEq, Clic)]
pub struct SubmoduleArgs {
    /// Only print error messages
    #[clic(short = 'q', local)]
    pub quiet: bool,
    /// Use commit stored in index
    #[clic(local)]
    pub cached: bool,
    #[clic(subcommand)]
    pub action: Option<SubmoduleAction>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct SwitchArgs {
    /// Create and switch to a new branch
    #[clic(short = 'c')]
    pub create: Option<String>,
    /// Create/reset and switch to a branch
    #[clic(short = 'C')]
    pub force_create: Option<String>,
    /// Throw away local modifications
    pub discard_changes: bool,
    #[clic(flatten)]
    pub common: CheckoutCommonOpts,
    #[clic(positional)]
    pub branch: Option<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct TagArgs {
    /// List tag names
    #[clic(short = 'l')]
    pub list: bool,
    /// Print <n> lines of each tag message
    #[clic(short = 'n', long = "lines", default_missing_value = "1")]
    pub lines: Option<u32>,
    /// Delete tags
    #[clic(short = 'd')]
    pub delete: bool,
    /// Verify tags
    #[clic(short = 'v')]
    pub verify: bool,
    /// Annotated tag, needs a message
    #[clic(short = 'a')]
    pub annotate: bool,
    /// Tag message
    #[clic(short = 'm')]
    pub message: Option<String>,
    /// Read message from file
    #[clic(short = 'F', value_hint = "path")]
    pub file: Option<clic::Path>,
    /// Add custom trailer(s)
    #[clic(default)]
    pub trailer: Vec<String>,
    /// Force edit of tag message
    #[clic(short = 'e')]
    pub edit: bool,
    /// Annotated and GPG-signed tag
    #[clic(short = 's')]
    pub sign: bool,
    /// How to strip spaces and #comments from message
    pub cleanup: Option<String>,
    /// Use another key to sign the tag
    #[clic(short = 'u')]
    pub local_user: Option<String>,
    /// Replace the tag if exists
    #[clic(short = 'f')]
    pub force: bool,
    /// Create a reflog
    pub create_reflog: bool,
    #[clic(flatten)]
    pub filter: RefFilterOpts,
    #[clic(positional, default)]
    pub args: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub enum WorktreeAction {
    /// Create a new working tree
    Add {
        #[clic(short = 'f')]
        force: bool,
        detach: bool,
        #[clic(default = true)]
        checkout: bool,
        lock: bool,
        reason: Option<String>,
        orphan: bool,
        #[clic(short = 'b')]
        branch: Option<String>,
        #[clic(short = 'B')]
        force_branch: Option<String>,
        #[clic(positional, value_hint = "dir")]
        path: clic::Path,
        #[clic(positional)]
        commit_ish: Option<String>,
    },
    /// List details of each working tree
    List {
        #[clic(short = 'v')]
        verbose: bool,
        porcelain: bool,
        #[clic(short = 'z', long = "null")]
        null_terminated: bool,
    },
    /// Prevent a working tree from being pruned
    Lock {
        reason: Option<String>,
        #[clic(positional, non_empty)]
        worktree: String,
    },
    /// Move a working tree to a new location
    Move {
        #[clic(positional, non_empty)]
        worktree: String,
        #[clic(positional, value_hint = "dir")]
        new_path: clic::Path,
    },
    /// Prune working tree information
    Prune {
        #[clic(short = 'n')]
        dry_run: bool,
        #[clic(short = 'v')]
        verbose: bool,
        expire: Option<String>,
    },
    /// Remove a working tree
    Remove {
        #[clic(short = 'f')]
        force: bool,
        #[clic(positional, non_empty)]
        worktree: String,
    },
    /// Repair working tree administrative files
    Repair {
        #[clic(positional, default)]
        paths: Vec<clic::Path>,
    },
    /// Unlock a working tree
    Unlock {
        #[clic(positional, non_empty)]
        worktree: String,
    },
}

#[derive(Debug, PartialEq, Clic)]
pub struct BlameArgs {
    /// Show blame entries incrementally
    pub incremental: bool,
    /// Show blank SHA-1 for boundary commits
    #[clic(short = 'b', long = "blank-boundary")]
    pub blank_boundary: bool,
    /// Do not treat root commits as boundaries
    pub root: bool,
    /// Show work cost statistics
    pub show_stats: bool,
    /// Force progress reporting
    pub progress: bool,
    /// Show output score for blame entries
    pub score_debug: bool,
    /// Show original filename
    #[clic(short = 'f')]
    pub show_name: bool,
    /// Show original line number
    #[clic(short = 'n')]
    pub show_number: bool,
    /// Machine-consumable porcelain format
    #[clic(short = 'p')]
    pub porcelain: bool,
    /// Porcelain format with per-line commit info
    pub line_porcelain: bool,
    /// Use git-annotate output mode
    #[clic(short = 'c', long = "compat")]
    pub compat: bool,
    /// Show raw timestamp
    #[clic(short = 't', long = "raw-timestamp")]
    pub raw_timestamp: bool,
    /// Show long commit SHA1
    #[clic(short = 'l', long = "long-rev")]
    pub long_rev: bool,
    /// Suppress author name and timestamp
    #[clic(short = 's', long = "suppress-author")]
    pub suppress_author: bool,
    /// Show author email instead of name
    #[clic(short = 'e')]
    pub show_email: bool,
    /// Ignore whitespace differences
    #[clic(short = 'w', long = "ignore-whitespace")]
    pub ignore_whitespace: bool,
    /// Ignore revision when blaming
    #[clic(default)]
    pub ignore_rev: Vec<String>,
    /// Ignore revisions from file
    #[clic(default, value_hint = "path")]
    pub ignore_revs_file: Vec<clic::Path>,
    /// Color redundant metadata differently
    pub color_lines: bool,
    /// Color lines by age
    pub color_by_age: bool,
    /// Spend extra cycles to find better match
    pub minimal: bool,
    /// Use revisions from file
    #[clic(short = 'S', long = "revs-file", value_hint = "path")]
    pub revs_file: Option<clic::Path>,
    /// Use file contents as final image
    #[clic(value_hint = "path")]
    pub contents: Option<clic::Path>,
    /// Detect line copies
    #[clic(short = 'C', long = "detect-copies", default_missing_value = "")]
    pub detect_copies: Option<String>,
    /// Detect line movements
    #[clic(short = 'M', long = "detect-moves", default_missing_value = "")]
    pub detect_moves: Option<String>,
    /// Process only line range
    #[clic(short = 'L', default)]
    pub line_range: Vec<String>,
    /// Abbreviate object names
    #[clic(default_missing_value = "default")]
    pub abbrev: Option<String>,
    #[clic(positional)]
    pub rev_or_file: Option<String>,
    #[clic(positional, last, default)]
    pub file: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct ApplyArgs {
    /// Don't apply changes matching path
    #[clic(default)]
    pub exclude: Vec<String>,
    /// Apply changes matching path
    #[clic(default)]
    pub include: Vec<String>,
    /// Remove <num> leading slashes from diff paths
    #[clic(short = 'p', long = "strip")]
    pub strip: Option<u32>,
    /// Apply additions made by the patch (negate with --no-add)
    #[clic(default = true)]
    pub add: bool,
    /// Output diffstat instead of applying
    pub stat: bool,
    /// Output numeric diffstat
    pub numstat: bool,
    /// Output summary instead of applying
    pub summary: bool,
    /// Check if patch is applicable
    pub check: bool,
    /// Ensure patch is applicable to current index
    pub index: bool,
    /// Mark new files with intent-to-add
    #[clic(short = 'N')]
    pub intent_to_add: bool,
    /// Apply patch without touching working tree
    pub cached: bool,
    /// Accept patches touching outside working area
    pub unsafe_paths: bool,
    /// Also apply patch with --stat/--summary/--check
    pub apply: bool,
    /// Attempt three-way merge
    #[clic(short = '3', long = "3way")]
    pub three_way: bool,
    /// Resolve conflicts with our version
    pub ours: bool,
    /// Resolve conflicts with their version
    pub theirs: bool,
    /// Resolve conflicts with union version
    pub union: bool,
    /// Build temporary index from embedded info
    #[clic(value_hint = "path")]
    pub build_fake_ancestor: Option<clic::Path>,
    /// Paths separated with NUL character
    #[clic(short = 'z', long = "null")]
    pub null_terminated: bool,
    /// Ensure at least <n> lines of context match
    #[clic(short = 'C', long = "context")]
    pub context: Option<u32>,
    /// Detect whitespace errors
    pub whitespace: Option<String>,
    /// Ignore changes in whitespace
    pub ignore_space_change: bool,
    /// Ignore whitespace differences
    pub ignore_whitespace: bool,
    /// Apply patch in reverse
    #[clic(short = 'R')]
    pub reverse: bool,
    /// Don't expect context lines
    pub unidiff_zero: bool,
    /// Leave rejected hunks in *.rej files
    pub reject: bool,
    /// Allow overlapping hunks
    pub allow_overlap: bool,
    /// Be more verbose
    #[clic(short = 'v')]
    pub verbose: bool,
    /// Be more quiet
    #[clic(short = 'q')]
    pub quiet: bool,
    /// Tolerate inaccurate EOF newlines
    pub inaccurate_eof: bool,
    /// Do not trust line counts in hunk headers
    pub recount: bool,
    /// Prepend root directory to filenames
    #[clic(value_hint = "dir")]
    pub directory: Option<clic::Path>,
    /// Don't return error for empty patches
    pub allow_empty: bool,
    #[clic(positional, default)]
    pub patches: Vec<clic::Path>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct RevParseArgs {
    /// Verify that exactly one parameter is provided and resolves to a single object
    pub verify: bool,
    /// Only meaningful with --verify; do not output errors
    #[clic(short = 'q')]
    pub quiet: bool,
    /// Shorten object name to a unique prefix
    #[clic(default_missing_value = "default")]
    pub short: Option<String>,
    /// Output symbolic full name of ref
    pub symbolic_full_name: bool,
    /// Output abbreviated ref name
    pub abbrev_ref: bool,
    /// Show path of top-level directory of working tree
    pub show_toplevel: bool,
    /// Show path of .git directory
    pub git_dir: bool,
    /// Show common git directory
    pub git_common_dir: bool,
    /// Print "true" if inside a bare repository
    pub is_bare_repository: bool,
    /// Print "true" if inside working tree
    pub is_inside_work_tree: bool,
    /// Print "true" if inside .git directory
    pub is_inside_git_dir: bool,
    /// Show prefix path relative to top-level directory
    pub show_prefix: bool,
    /// Show path of superproject working tree
    pub show_superproject_working_tree: bool,
    /// Parse options mode
    pub parseopt: bool,
    /// Shell-quote arguments
    pub sq_quote: bool,
    #[clic(positional, default)]
    pub args: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct LsFilesArgs {
    /// Separate paths with NUL character
    #[clic(short = 'z', long = "null")]
    pub null_terminated: bool,
    /// Identify file status with tags
    #[clic(short = 't', long = "status-tags")]
    pub status_tags: bool,
    /// Lowercase letters for assume-unchanged files
    #[clic(short = 'v', long = "assume-unchanged")]
    pub assume_unchanged: bool,
    /// Lowercase letters for fsmonitor-clean files
    #[clic(short = 'f', long = "fsmonitor-clean")]
    pub fsmonitor_clean: bool,
    /// Show cached files in output
    #[clic(short = 'c')]
    pub cached: bool,
    /// Show deleted files in output
    #[clic(short = 'd')]
    pub deleted: bool,
    /// Show modified files in output
    #[clic(short = 'm')]
    pub modified: bool,
    /// Show other (untracked) files in output
    #[clic(short = 'o')]
    pub others: bool,
    /// Show ignored files in output
    #[clic(short = 'i')]
    pub ignored: bool,
    /// Show staged contents' object name
    #[clic(short = 's')]
    pub stage: bool,
    /// Show files on filesystem that need to be removed
    #[clic(short = 'k')]
    pub killed: bool,
    /// Show 'other' directories' names only
    pub directory: bool,
    /// Show line endings of files
    pub eol: bool,
    /// Show empty directories
    #[clic(default = true)]
    pub empty_directory: bool,
    /// Show unmerged files in output
    #[clic(short = 'u')]
    pub unmerged: bool,
    /// Show resolve-undo information
    pub resolve_undo: bool,
    /// Skip files matching pattern
    #[clic(short = 'x', default)]
    pub exclude: Vec<String>,
    /// Read exclude patterns from file
    #[clic(short = 'X', default, value_hint = "path")]
    pub exclude_from: Vec<clic::Path>,
    /// Read additional per-directory exclude patterns
    pub exclude_per_directory: Option<String>,
    /// Add standard git exclusions
    pub exclude_standard: bool,
    /// Make output relative to project top directory
    pub full_name: bool,
    /// Recurse through submodules
    pub recurse_submodules: bool,
    /// Error if any file is not in the index
    pub error_unmatch: bool,
    /// Pretend paths removed since tree-ish are still present
    pub with_tree: Option<String>,
    /// Abbreviate object names
    #[clic(default_missing_value = "default")]
    pub abbrev: Option<String>,
    /// Show debugging data
    pub debug: bool,
    /// Suppress duplicate entries
    pub deduplicate: bool,
    /// Show sparse directories
    pub sparse: bool,
    /// Format to use for output
    pub format: Option<String>,
    #[clic(positional, default)]
    pub files: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub struct ShowRefArgs {
    /// Only show tags
    pub tags: bool,
    /// Only show branches
    #[clic(alias = "heads")]
    pub branches: bool,
    /// Check for reference existence without resolving
    pub exists: bool,
    /// Stricter reference checking
    pub verify: bool,
    /// Show the HEAD reference
    pub head: bool,
    /// Dereference tags into object IDs
    #[clic(short = 'd')]
    pub dereference: bool,
    /// Only show SHA1 hash
    #[clic(short = 's', default_missing_value = "full")]
    pub hash: Option<String>,
    /// Abbreviate object names
    #[clic(default_missing_value = "default")]
    pub abbrev: Option<String>,
    /// Do not print results to stdout
    #[clic(short = 'q')]
    pub quiet: bool,
    /// Show refs from stdin not in local repository
    #[clic(default_missing_value = "")]
    pub exclude_existing: Option<String>,
    #[clic(positional, default)]
    pub patterns: Vec<String>,
}

#[derive(Debug, PartialEq, Clic)]
pub enum GitCommand {
    /// Add file contents to the index
    Add(Box<AddArgs>),
    /// Apply a series of patches from a mailbox
    Am(Box<AmArgs>),
    /// Create an archive of files from a named tree
    Archive(Box<ArchiveArgs>),
    /// Use binary search to find the commit that introduced a bug
    Bisect {
        #[clic(subcommand)]
        action: BisectAction,
    },
    /// List, create, or delete branches
    Branch(Box<BranchArgs>),
    /// Move objects and refs by archive
    Bundle {
        #[clic(subcommand)]
        action: BundleAction,
    },
    /// Switch branches or restore working tree files
    #[clic(alias = "co")]
    Checkout(Box<CheckoutArgs>),
    /// Apply the changes introduced by some existing commits
    CherryPick(Box<CherryPickArgs>),
    /// Remove untracked files from the working tree
    Clean(Box<CleanArgs>),
    /// Clone a repository into a new directory
    Clone(Box<CloneArgs>),
    /// Record changes to the repository
    #[clic(alias = "ci", hidden_alias = "cm")]
    Commit(Box<CommitArgs>),
    /// Get and set repository or global options
    Config {
        #[clic(subcommand)]
        action: ConfigAction,
    },
    /// Give an object a human readable name based on an available ref
    Describe(Box<DescribeArgs>),
    /// Show changes between commits, commit and working tree, etc
    Diff(Box<DiffArgs>),
    /// Download objects and refs from another repository
    Fetch(Box<FetchArgs>),
    /// Prepare patches for e-mail submission
    FormatPatch(Box<FormatPatchArgs>),
    /// Cleanup unnecessary files and optimize the local repository
    Gc(Box<GcArgs>),
    /// Print lines matching a pattern
    Grep(Box<GrepArgs>),
    /// Create an empty Git repository or reinitialize an existing one
    Init(Box<InitArgs>),
    /// Show commit logs
    Log(Box<LogArgs>),
    /// Run tasks to optimize Git repository data
    Maintenance {
        #[clic(subcommand)]
        action: MaintenanceAction,
    },
    /// Join two or more development histories together
    Merge(Box<MergeArgs>),
    /// Move or rename a file, a directory, or a symlink
    Mv(Box<MvArgs>),
    /// Add or inspect object notes
    Notes(Box<NotesArgs>),
    /// Fetch from and integrate with another repository or a local branch
    Pull(Box<PullArgs>),
    /// Update remote refs along with associated objects
    Push(Box<PushArgs>),
    /// Compare two commit ranges
    RangeDiff(Box<RangeDiffArgs>),
    /// Reapply commits on top of another base tip
    Rebase(Box<RebaseArgs>),
    /// Manage reflog information
    Reflog {
        #[clic(subcommand)]
        action: Option<ReflogAction>,
    },
    /// Manage tracked repositories
    Remote(Box<RemoteArgs>),
    /// Pack unpacked objects in a repository
    Repack(Box<RepackArgs>),
    /// Create, list, delete refs to replace objects
    Replace(Box<ReplaceArgs>),
    /// Reset current HEAD to the specified state
    Reset(Box<ResetArgs>),
    /// Restore working tree files
    Restore(Box<RestoreArgs>),
    /// Revert some existing commits
    Revert(Box<RevertArgs>),
    /// Remove files from the working tree and from the index
    Rm(Box<RmArgs>),
    /// Summarize `git log` output
    Shortlog(Box<ShortlogArgs>),
    /// Show various types of objects
    Show(Box<ShowArgs>),
    /// Reduce working tree to a subset of tracked files
    SparseCheckout {
        #[clic(subcommand)]
        action: SparseCheckoutAction,
    },
    /// Stash changes in a dirty working directory away
    Stash {
        #[clic(subcommand)]
        action: Option<StashAction>,
    },
    /// Show the working tree status
    Status(Box<StatusArgs>),
    /// Initialize, update or inspect submodules
    Submodule(Box<SubmoduleArgs>),
    /// Switch branches
    Switch(Box<SwitchArgs>),
    /// Create, list, delete or verify a tag object signed with GPG
    Tag(Box<TagArgs>),
    /// Manage multiple working trees
    Worktree {
        #[clic(subcommand)]
        action: WorktreeAction,
    },
    /// Show what revision and author last modified each line of a file
    Blame(Box<BlameArgs>),
    /// Apply a patch to files and/or to the index
    Apply(Box<ApplyArgs>),
    /// Pick out and massage parameters
    RevParse(Box<RevParseArgs>),
    /// Show information about files in the index and the working tree
    LsFiles(Box<LsFilesArgs>),
    /// List references in a local repository
    ShowRef(Box<ShowRefArgs>),
    /// Forward unknown subcommands to external `git-*` plugins
    #[clic(external)]
    External(Vec<OsString>),
}

/// Distributed version control CLI modeled after `git` 2.47.0.
#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "git",
    version = "2.47.0",
    discover(system, user, local),
    config_name = "gitconfig",
    meta(
        short_config = false,
        config = "clic-config",
        interactive = "clic-interactive"
    )
)]
pub struct GitCli {
    /// Run as if git was started in <path>
    #[clic(short = 'C', local, value_hint = "dir", default)]
    pub directory: Vec<clic::Path>,
    /// Pass a configuration parameter to the command
    #[clic(short = 'c', local, default)]
    pub config_override: BTreeMap<String, String>,
    /// Pipe all output into pager (negate with -P / --no-pager)
    #[clic(short = 'p', local, negate_short = 'P', negate_long = "no-pager")]
    pub paginate: bool,
    /// Path to core Git programs
    #[clic(local, default_missing_value = "")]
    pub exec_path: Option<String>,
    /// Print path where HTML documentation is installed
    #[clic(local)]
    pub html_path: bool,
    /// Print the manpath for this version of Git
    #[clic(local)]
    pub man_path: bool,
    /// Print path where Info files are installed
    #[clic(local)]
    pub info_path: bool,
    /// Do not use replacement refs to replace Git objects
    #[clic(local, no_negate)]
    pub no_replace_objects: bool,
    /// Do not fetch missing objects from promisor remote on demand
    #[clic(local, no_negate)]
    pub no_lazy_fetch: bool,
    /// Do not perform optional operations that require locks
    #[clic(local, no_negate)]
    pub no_optional_locks: bool,
    /// Disable all advice hints
    #[clic(local, no_negate)]
    pub no_advice: bool,
    /// Treat repository as a bare repository
    #[clic(local)]
    pub bare: bool,
    /// Set the path to the repository
    #[clic(local, value_hint = "dir")]
    pub git_dir: Option<clic::Path>,
    /// Set the path to the working tree
    #[clic(local, value_hint = "dir")]
    pub work_tree: Option<clic::Path>,
    /// Set the Git namespace
    #[clic(local)]
    pub namespace: Option<String>,
    /// Like -c, reading value from an environment variable
    #[clic(local, default)]
    pub config_env: BTreeMap<String, String>,
    /// Treat pathspecs literally
    #[clic(local)]
    pub literal_pathspecs: bool,
    /// Add glob magic to all pathspecs
    #[clic(local)]
    pub glob_pathspecs: bool,
    /// Add literal magic to all pathspecs
    #[clic(local)]
    pub noglob_pathspecs: bool,
    /// Add icase magic to all pathspecs
    #[clic(local)]
    pub icase_pathspecs: bool,
    /// Read gitattributes from tree-ish
    #[clic(local)]
    pub attr_source: Option<String>,
    #[clic(subcommand)]
    pub cmd: GitCommand,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::famous_clis::support::TempDir;
    use clic::{ErrorKind, Outcome, ParseOptions};

    #[test]
    fn git_nested_subcommand_aliases_last_positional_and_missing_values() {
        let Outcome::Run(parsed) = GitCli::parse_from(
            [
                "-c",
                "user.name=Alice",
                "--paginate",
                "ci",
                "-am",
                "initial commit",
                "--no-verify",
                "-S",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(parsed.value.config_override["user.name"], "Alice");
        assert!(parsed.value.paginate);
        let GitCommand::Commit(commit) = parsed.value.cmd else {
            panic!("expected Commit");
        };
        assert_eq!(commit.message, ["initial commit"]);
        assert!(commit.all);
        assert!(commit.no_verify);
        assert_eq!(commit.gpg_sign.as_deref(), Some("default"));
        assert!(!commit.amend);

        let Outcome::Run(hidden) =
            GitCli::parse_from(["cm", "-SKEY99"], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected Run");
        };
        let GitCommand::Commit(hidden_commit) = hidden.value.cmd else {
            panic!("expected Commit");
        };
        assert!(hidden_commit.message.is_empty());
        assert!(!hidden_commit.all);
        assert!(!hidden_commit.no_verify);
        assert_eq!(hidden_commit.gpg_sign.as_deref(), Some("KEY99"));

        let Outcome::Run(co) = GitCli::parse_from(
            ["co", "main", "--", "src/lib.rs", "--weird-file"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        let GitCommand::Checkout(checkout) = co.value.cmd else {
            panic!("expected Checkout");
        };
        assert_eq!(checkout.branch, None);
        assert_eq!(checkout.rev.as_deref(), Some("main"));
        assert_eq!(checkout.paths, ["src/lib.rs", "--weird-file"]);

        let Outcome::Run(rem) = GitCli::parse_from(
            ["remote", "add", "origin", "https://example.com/repo.git"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        let GitCommand::Remote(remote) = rem.value.cmd else {
            panic!("expected Remote");
        };
        let Some(RemoteAction::Add { name, url, .. }) = remote.action else {
            panic!("expected RemoteAction::Add");
        };
        assert_eq!(name, "origin");
        assert_eq!(url, "https://example.com/repo.git");
    }

    #[test]
    fn git_local_root_options_pager_negation_and_subcommand_flag_reuse() {
        let Outcome::Run(parsed) = GitCli::parse_from(
            [
                "-C", "repo", "-C", "sub", "-p", "-P", "commit", "-c", "HEAD", "-m", "msg",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(parsed.value.directory.len(), 2);
        assert!(parsed.value.directory[0].0.ends_with("repo"));
        assert!(parsed.value.directory[1].0.ends_with("sub"));
        assert!(!parsed.value.paginate);
        let GitCommand::Commit(commit) = parsed.value.cmd else {
            panic!("expected Commit");
        };
        assert_eq!(commit.reedit_message.as_deref(), Some("HEAD"));
        assert_eq!(commit.message, ["msg"]);

        let Outcome::Run(no_pager) = GitCli::parse_from(
            ["-p", "--no-pager", "add", "-p", "-i", "src/lib.rs"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert!(!no_pager.value.paginate);
        let GitCommand::Add(add) = no_pager.value.cmd else {
            panic!("expected Add");
        };
        assert!(add.patch);
        assert!(add.interactive);
        assert_eq!(add.pathspecs, ["src/lib.rs"]);

        let Outcome::Run(stash) = GitCli::parse_from(
            ["stash", "push", "-u", "-m", "wip", "src/main.rs"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        let GitCommand::Stash {
            action: Some(StashAction::Push(push)),
        } = stash.value.cmd
        else {
            panic!("expected StashAction::Push");
        };
        assert!(push.include_untracked);
        assert_eq!(push.message.as_deref(), Some("wip"));
        assert_eq!(push.pathspecs, ["src/main.rs"]);

        let Outcome::Run(diff) = GitCli::parse_from(
            ["diff", "-u", "-s", "--staged", "HEAD", "--", "Cargo.toml"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        let GitCommand::Diff(diff_args) = diff.value.cmd else {
            panic!("expected Diff");
        };
        assert!(!diff_args.diff.patch);
        assert!(diff_args.cached);
        assert_eq!(diff_args.commits, ["HEAD"]);
        assert_eq!(diff_args.paths, ["Cargo.toml"]);

        let local_err =
            GitCli::parse_from(["status", "--no-pager"], Vec::<(&str, &str)>::new()).unwrap_err();
        assert_eq!(local_err.kind(), ErrorKind::Usage);
    }

    #[test]
    fn git_external_subcommand_no_negate_and_discovery() {
        let Outcome::Run(ext) = GitCli::parse_from(
            ["lfs", "pull", "--include=*.bin", "-X", "foo"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(
            ext.value.cmd,
            GitCommand::External(vec![
                OsString::from("lfs"),
                OsString::from("pull"),
                OsString::from("--include=*.bin"),
                OsString::from("-X"),
                OsString::from("foo"),
            ])
        );

        let err = GitCli::parse_from(["commit", "--no-no-verify"], Vec::<(&str, &str)>::new())
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Usage);

        let help = clic::render_help::<GitCli>();
        assert!(help.contains("ci"), "{help}");
        assert!(!help.contains("cm"), "{help}");

        let tmp = TempDir::new("git-discover");
        let sys = tmp.path().join("etc");
        let xdg = tmp.path().join("xdg");
        let work = tmp.path().join("work");
        tmp.write("etc/git/config.toml", "[log]\nmax_count = 10\n");
        tmp.write("xdg/git/config.toml", "[log]\noneline = true\n");
        tmp.write("work/gitconfig.toml", "[log]\nmax_count = 5\n");

        let Outcome::Run(disc) = GitCli::parse_with(
            ["log", "--decorate"],
            [("XDG_CONFIG_HOME", xdg.to_str().unwrap())],
            ParseOptions::new()
                .with_cwd(&work)
                .with_system_config_dir(&sys),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(disc.files.len(), 3);
        let GitCommand::Log(log) = disc.value.cmd else {
            panic!("expected Log");
        };
        assert_eq!(log.max_count, Some(5));
        assert_eq!(log.decorate.as_deref(), Some("short"));
        assert!(log.oneline);
    }
}
