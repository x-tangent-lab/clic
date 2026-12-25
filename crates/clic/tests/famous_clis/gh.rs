//! Famous CLI example 18: `gh` (GitHub CLI 2.62.0).
//! Exercises all 26 command groups, `default` subcommand, 2-level nested
//! subcommands, `hidden` subcommand, `external` extension forwarding,
//! `interactive` with `prompt = "..."` and `no_prompt`, `Secret<T>` with
//! `allow_cli`, `Format` + `Color` packs, `hidden` and `deprecated` remaps,
//! and `--completions bash|zsh|fish`.

use std::ffi::OsString;

use clic::{Clic, Color, Format, Secret};

/// Shared `--json` / `--jq` / `--template` query formatting options.
#[derive(Debug, Default, PartialEq, Clic)]
pub struct JsonQueryOpts {
    #[clic(short = 'q')]
    pub jq: Option<String>,
    pub json: Option<String>,
    #[clic(short = 't')]
    pub template: Option<String>,
}

/// Supported shells for `gh completion`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Clic)]
pub enum GhShell {
    Bash,
    Zsh,
    Fish,
    Powershell,
}

/// Options for `gh status`.
#[derive(Debug, Default, PartialEq, Clic)]
pub struct StatusArgs {
    #[clic(short = 'e', delimiter = ',', default)]
    pub exclude: Vec<String>,
    #[clic(short = 'o')]
    pub org: Option<String>,
}

/// Options for `gh browse`.
#[derive(Debug, PartialEq, Clic)]
pub struct BrowseArgs {
    #[clic(short = 'b')]
    pub branch: Option<String>,
    #[clic(short = 'c', default_missing_value = "last")]
    pub commit: Option<String>,
    #[clic(short = 'n', no_negate)]
    pub no_browser: bool,
    #[clic(short = 'p')]
    pub projects: bool,
    #[clic(short = 'r')]
    pub releases: bool,
    #[clic(short = 's')]
    pub settings: bool,
    #[clic(short = 'w')]
    pub wiki: bool,
    #[clic(positional)]
    pub target: Option<String>,
}

/// Options for `gh api`.
#[derive(Debug, PartialEq, Clic)]
pub struct ApiArgs {
    pub cache: Option<String>,
    #[clic(short = 'F', default)]
    pub field: Vec<String>,
    #[clic(short = 'H', default)]
    pub header: Vec<String>,
    pub hostname: Option<String>,
    #[clic(short = 'i')]
    pub include: bool,
    #[clic(value_hint = "path")]
    pub input: Option<clic::Path>,
    #[clic(short = 'q')]
    pub jq: Option<String>,
    #[clic(short = 'X')]
    pub method: Option<String>,
    pub paginate: bool,
    #[clic(short = 'p', default)]
    pub preview: Vec<String>,
    #[clic(short = 'f', default)]
    pub raw_field: Vec<String>,
    pub silent: bool,
    pub slurp: bool,
    #[clic(short = 't')]
    pub template: Option<String>,
    pub verbose: bool,
    #[clic(positional, non_empty)]
    pub endpoint: String,
}

/// `gh auth` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum AuthCmd {
    /// Log in to a GitHub account
    Login {
        #[clic(short = 'p')]
        git_protocol: Option<String>,
        #[clic(short = 'h')]
        hostname: Option<String>,
        insecure_storage: bool,
        #[clic(short = 's', delimiter = ',', default)]
        scopes: Vec<String>,
        #[clic(short = 'w')]
        web: bool,
        with_token: bool,
    },
    /// Log out of a GitHub account
    Logout {
        #[clic(short = 'h')]
        hostname: Option<String>,
        #[clic(short = 'u')]
        user: Option<String>,
    },
    /// Refresh stored authentication credentials
    Refresh {
        #[clic(short = 'h')]
        hostname: Option<String>,
        insecure_storage: bool,
        #[clic(short = 'r', delimiter = ',', default)]
        remove_scopes: Vec<String>,
        #[clic(short = 's', delimiter = ',', default)]
        scopes: Vec<String>,
    },
    /// Setup git with GitHub CLI
    SetupGit {
        #[clic(short = 'f')]
        force: bool,
        #[clic(short = 'h')]
        hostname: Option<String>,
    },
    /// View all accounts and authentication status
    Status {
        active: bool,
        #[clic(short = 'h')]
        hostname: Option<String>,
        #[clic(short = 't')]
        show_token: bool,
    },
    /// Switch active GitHub account
    Switch {
        #[clic(short = 'h')]
        hostname: Option<String>,
        #[clic(short = 'u')]
        user: Option<String>,
    },
    /// Print the authentication token gh uses for a hostname and account
    Token {
        #[clic(short = 'h')]
        hostname: Option<String>,
        #[clic(short = 'u')]
        user: Option<String>,
    },
}

/// `gh cache` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum CacheCmd {
    /// Delete GitHub Actions caches
    Delete {
        #[clic(short = 'a')]
        all: bool,
        #[clic(positional)]
        cache_id: Option<String>,
    },
    /// List GitHub Actions caches
    #[clic(alias = "ls")]
    List {
        #[clic(flatten)]
        query: JsonQueryOpts,
        #[clic(short = 'k')]
        key: Option<String>,
        #[clic(short = 'L', default = 30)]
        limit: u16,
        #[clic(short = 'O')]
        order: Option<String>,
        #[clic(short = 'r', long = "ref")]
        ref_name: Option<String>,
        #[clic(short = 'S')]
        sort: Option<String>,
    },
}

/// Options for `gh codespace create`.
#[derive(Debug, PartialEq, Clic)]
pub struct CodespaceCreateArgs {
    #[clic(short = 'b')]
    pub branch: Option<String>,
    pub default_permissions: bool,
    pub devcontainer_path: Option<String>,
    #[clic(short = 'd')]
    pub display_name: Option<String>,
    pub idle_timeout: Option<String>,
    #[clic(short = 'l')]
    pub location: Option<String>,
    #[clic(short = 'm')]
    pub machine: Option<String>,
    pub retention_period: Option<String>,
    #[clic(short = 's')]
    pub status: bool,
    #[clic(short = 'w')]
    pub web: bool,
}

/// `gh codespace` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum CodespaceCmd {
    /// Open a codespace in Visual Studio Code
    Code {
        #[clic(short = 'c')]
        codespace: Option<String>,
        insiders: bool,
        repo_owner: Option<String>,
        #[clic(short = 'w')]
        web: bool,
    },
    /// Copy files between local and remote file systems
    Cp {
        #[clic(short = 'c')]
        codespace: Option<String>,
        #[clic(short = 'e')]
        expand: bool,
        #[clic(short = 'p')]
        profile: Option<String>,
        #[clic(short = 'r')]
        recursive: bool,
        repo_owner: Option<String>,
        #[clic(positional, default)]
        paths: Vec<String>,
        #[clic(positional, last, default)]
        scp_flags: Vec<String>,
    },
    /// Create a codespace
    Create(Box<CodespaceCreateArgs>),
    /// Delete codespaces
    Delete {
        all: bool,
        #[clic(short = 'c')]
        codespace: Option<String>,
        days: Option<u32>,
        #[clic(short = 'f')]
        force: bool,
        #[clic(short = 'o')]
        org: Option<String>,
        repo_owner: Option<String>,
        #[clic(short = 'u')]
        user: Option<String>,
    },
    /// Edit a codespace
    Edit {
        #[clic(short = 'c')]
        codespace: Option<String>,
        #[clic(short = 'd')]
        display_name: Option<String>,
        #[clic(short = 'm')]
        machine: Option<String>,
        repo_owner: Option<String>,
    },
    /// Open a codespace in JupyterLab
    Jupyter {
        #[clic(short = 'c')]
        codespace: Option<String>,
        repo_owner: Option<String>,
    },
    /// List codespaces
    #[clic(alias = "ls")]
    List {
        #[clic(flatten)]
        query: JsonQueryOpts,
        #[clic(short = 'L', default = 30)]
        limit: u16,
        #[clic(short = 'o')]
        org: Option<String>,
        #[clic(short = 'u')]
        user: Option<String>,
        #[clic(short = 'w')]
        web: bool,
    },
    /// Access codespace logs
    Logs {
        #[clic(short = 'c')]
        codespace: Option<String>,
        #[clic(short = 'f')]
        follow: bool,
        repo_owner: Option<String>,
    },
    /// List ports in a codespace
    Ports {
        #[clic(flatten)]
        query: JsonQueryOpts,
        #[clic(short = 'c')]
        codespace: Option<String>,
        repo_owner: Option<String>,
    },
    /// Rebuild a codespace
    Rebuild {
        #[clic(short = 'c')]
        codespace: Option<String>,
        full: bool,
        repo_owner: Option<String>,
    },
    /// SSH into a codespace
    Ssh {
        #[clic(short = 'c')]
        codespace: Option<String>,
        ssh_config: bool,
        #[clic(short = 'd')]
        debug: bool,
        #[clic(value_hint = "path")]
        debug_file: Option<clic::Path>,
        profile: Option<String>,
        repo_owner: Option<String>,
        server_port: Option<u16>,
        #[clic(positional, last, default)]
        ssh_args: Vec<String>,
    },
    /// Stop a running codespace
    Stop {
        #[clic(short = 'c')]
        codespace: Option<String>,
        #[clic(short = 'o')]
        org: Option<String>,
        repo_owner: Option<String>,
        #[clic(short = 'u')]
        user: Option<String>,
    },
    /// View details about a codespace
    View {
        #[clic(flatten)]
        query: JsonQueryOpts,
        #[clic(short = 'c')]
        codespace: Option<String>,
        repo_owner: Option<String>,
    },
}

/// `gh gist` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum GistCmd {
    /// Clone a gist locally
    Clone {
        #[clic(positional, non_empty)]
        gist: String,
        #[clic(positional, value_hint = "dir")]
        directory: Option<clic::Path>,
        #[clic(positional, last, default)]
        gitflags: Vec<String>,
    },
    /// Create a new gist
    #[clic(alias = "new")]
    Create {
        #[clic(short = 'd')]
        desc: Option<String>,
        #[clic(short = 'f')]
        filename: Option<String>,
        #[clic(short = 'p')]
        public: bool,
        #[clic(short = 'w')]
        web: bool,
        #[clic(positional, default)]
        files: Vec<String>,
    },
    /// Delete a gist
    Delete {
        #[clic(positional, non_empty)]
        gist: String,
    },
    /// Edit one of your gists
    Edit {
        #[clic(short = 'a')]
        add: Option<String>,
        #[clic(short = 'd')]
        desc: Option<String>,
        #[clic(short = 'f')]
        filename: Option<String>,
        #[clic(short = 'r')]
        remove: Option<String>,
        #[clic(positional, non_empty)]
        gist: String,
    },
    /// List your gists
    #[clic(alias = "ls")]
    List {
        #[clic(short = 'L', default = 10)]
        limit: u16,
        public: bool,
        secret: bool,
    },
    /// Rename a file in a gist
    Rename {
        #[clic(positional, non_empty)]
        gist: String,
        #[clic(positional, non_empty)]
        old_filename: String,
        #[clic(positional, non_empty)]
        new_filename: String,
    },
    /// View a gist
    View {
        #[clic(short = 'f')]
        filename: Option<String>,
        files: bool,
        #[clic(short = 'r')]
        raw: bool,
        #[clic(short = 'w')]
        web: bool,
        #[clic(positional)]
        gist: Option<String>,
    },
}

/// Options for `gh issue create`.
#[derive(Debug, PartialEq, Clic)]
pub struct IssueCreateArgs {
    #[clic(short = 'a', default)]
    pub assignee: Vec<String>,
    #[clic(short = 'b')]
    pub body: Option<String>,
    #[clic(short = 'F', value_hint = "path")]
    pub body_file: Option<clic::Path>,
    #[clic(short = 'l', default)]
    pub label: Vec<String>,
    #[clic(short = 'm')]
    pub milestone: Option<String>,
    #[clic(short = 'p', default)]
    pub project: Vec<String>,
    pub recover: Option<String>,
    #[clic(short = 'T')]
    pub template: Option<String>,
    #[clic(short = 't')]
    pub title: Option<String>,
    #[clic(short = 'w')]
    pub web: bool,
}

/// Options for `gh issue edit`.
#[derive(Debug, PartialEq, Clic)]
pub struct IssueEditArgs {
    #[clic(default)]
    pub add_assignee: Vec<String>,
    #[clic(default)]
    pub add_label: Vec<String>,
    #[clic(default)]
    pub add_project: Vec<String>,
    #[clic(short = 'b')]
    pub body: Option<String>,
    #[clic(short = 'F', value_hint = "path")]
    pub body_file: Option<clic::Path>,
    #[clic(short = 'm')]
    pub milestone: Option<String>,
    #[clic(default)]
    pub remove_assignee: Vec<String>,
    #[clic(default)]
    pub remove_label: Vec<String>,
    #[clic(default)]
    pub remove_project: Vec<String>,
    #[clic(short = 't')]
    pub title: Option<String>,
    #[clic(positional, non_empty)]
    pub targets: Vec<String>,
}

/// Options for `gh issue list`.
#[derive(Debug, PartialEq, Clic)]
pub struct IssueListArgs {
    #[clic(flatten)]
    pub query: JsonQueryOpts,
    pub app: Option<String>,
    #[clic(short = 'a')]
    pub assignee: Option<String>,
    #[clic(short = 'A')]
    pub author: Option<String>,
    #[clic(short = 'l', default)]
    pub label: Vec<String>,
    #[clic(short = 'L', default = 30)]
    pub limit: u16,
    pub mention: Option<String>,
    #[clic(short = 'm')]
    pub milestone: Option<String>,
    #[clic(short = 'S')]
    pub search: Option<String>,
    #[clic(short = 's', default = "open")]
    pub state: String,
    #[clic(short = 'w')]
    pub web: bool,
}

/// `gh issue` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum IssueCmd {
    /// Close issue
    Close {
        #[clic(short = 'c')]
        comment: Option<String>,
        #[clic(short = 'r')]
        reason: Option<String>,
        #[clic(positional, non_empty)]
        target: String,
    },
    /// Add a comment to an issue
    Comment {
        #[clic(short = 'b')]
        body: Option<String>,
        #[clic(short = 'F', value_hint = "path")]
        body_file: Option<clic::Path>,
        edit_last: bool,
        #[clic(short = 'e')]
        editor: bool,
        #[clic(short = 'w')]
        web: bool,
        #[clic(positional, non_empty)]
        target: String,
    },
    /// Create a new issue
    #[clic(alias = "new")]
    Create(Box<IssueCreateArgs>),
    /// Delete issue
    Delete {
        yes: bool,
        #[clic(positional, non_empty)]
        target: String,
    },
    /// Manage linked branches for an issue
    Develop {
        base: Option<String>,
        branch_repo: Option<String>,
        #[clic(short = 'c')]
        checkout: bool,
        #[clic(short = 'l')]
        list: bool,
        #[clic(short = 'n')]
        name: Option<String>,
        #[clic(positional, non_empty)]
        target: String,
    },
    /// Edit issues
    Edit(Box<IssueEditArgs>),
    /// List issues in a repository
    #[clic(alias = "ls")]
    List(Box<IssueListArgs>),
    /// Lock issue conversation
    Lock {
        #[clic(short = 'r')]
        reason: Option<String>,
        #[clic(positional, non_empty)]
        target: String,
    },
    /// Pin an issue
    Pin {
        #[clic(positional, non_empty)]
        target: String,
    },
    /// Reopen issue
    Reopen {
        #[clic(short = 'c')]
        comment: Option<String>,
        #[clic(positional, non_empty)]
        target: String,
    },
    /// Show status of relevant issues
    Status {
        #[clic(flatten)]
        query: JsonQueryOpts,
    },
    /// Transfer issue to another repository
    Transfer {
        #[clic(positional, non_empty)]
        target: String,
        #[clic(positional, non_empty)]
        destination_repo: String,
    },
    /// Unlock issue conversation
    Unlock {
        #[clic(positional, non_empty)]
        target: String,
    },
    /// Unpin an issue
    Unpin {
        #[clic(positional, non_empty)]
        target: String,
    },
    /// View an issue
    View {
        #[clic(flatten)]
        query: JsonQueryOpts,
        #[clic(short = 'c')]
        comments: bool,
        #[clic(short = 'w')]
        web: bool,
        #[clic(positional, non_empty)]
        target: String,
    },
}

/// `gh org` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum OrgCmd {
    /// List organizations for the authenticated user
    #[clic(alias = "ls")]
    List {
        #[clic(short = 'L', default = 30)]
        limit: u16,
    },
}

/// Options for `gh pr create`.
#[derive(Debug, PartialEq, Clic)]
pub struct PrCreateArgs {
    #[clic(short = 't', prompt = "Pull request title", non_empty)]
    pub title: String,
    #[clic(short = 'b', default = "", no_prompt)]
    pub body: String,
    #[clic(short = 'd')]
    pub draft: bool,
    #[clic(short = 'a', default)]
    pub assignee: Vec<String>,
    #[clic(short = 'B')]
    pub base: Option<String>,
    #[clic(short = 'F', value_hint = "path")]
    pub body_file: Option<clic::Path>,
    pub dry_run: bool,
    #[clic(short = 'f')]
    pub fill: bool,
    pub fill_first: bool,
    pub fill_verbose: bool,
    #[clic(short = 'H')]
    pub head: Option<String>,
    #[clic(short = 'l', default)]
    pub label: Vec<String>,
    #[clic(short = 'm')]
    pub milestone: Option<String>,
    #[clic(no_negate)]
    pub no_maintainer_edit: bool,
    #[clic(short = 'p', default)]
    pub project: Vec<String>,
    pub recover: Option<String>,
    #[clic(short = 'r', default)]
    pub reviewer: Vec<String>,
    #[clic(short = 'T', value_hint = "path")]
    pub template: Option<clic::Path>,
    #[clic(short = 'w')]
    pub web: bool,
}

/// Options for `gh pr edit`.
#[derive(Debug, PartialEq, Clic)]
pub struct PrEditArgs {
    #[clic(default)]
    pub add_assignee: Vec<String>,
    #[clic(default)]
    pub add_label: Vec<String>,
    #[clic(default)]
    pub add_project: Vec<String>,
    #[clic(default)]
    pub add_reviewer: Vec<String>,
    #[clic(short = 'B')]
    pub base: Option<String>,
    #[clic(short = 'b')]
    pub body: Option<String>,
    #[clic(short = 'F', value_hint = "path")]
    pub body_file: Option<clic::Path>,
    #[clic(short = 'm')]
    pub milestone: Option<String>,
    #[clic(default)]
    pub remove_assignee: Vec<String>,
    #[clic(default)]
    pub remove_label: Vec<String>,
    #[clic(default)]
    pub remove_project: Vec<String>,
    #[clic(default)]
    pub remove_reviewer: Vec<String>,
    #[clic(short = 't')]
    pub title: Option<String>,
    #[clic(positional)]
    pub target: Option<String>,
}

/// Options for `gh pr list`.
#[derive(Debug, PartialEq, Clic)]
pub struct PrListArgs {
    #[clic(flatten)]
    pub query: JsonQueryOpts,
    pub app: Option<String>,
    #[clic(short = 'a')]
    pub assignee: Option<String>,
    #[clic(short = 'A')]
    pub author: Option<String>,
    #[clic(short = 'B')]
    pub base: Option<String>,
    #[clic(short = 'd')]
    pub draft: bool,
    #[clic(short = 'H')]
    pub head: Option<String>,
    #[clic(short = 'l', default)]
    pub label: Vec<String>,
    #[clic(short = 'L', default = 30, min = 1, max = 100)]
    pub limit: u16,
    #[clic(short = 'S')]
    pub search: Option<String>,
    #[clic(short = 's', default = "open")]
    pub state: String,
    #[clic(short = 'w')]
    pub web: bool,
}

/// Options for `gh pr merge`.
#[derive(Debug, PartialEq, Clic)]
pub struct PrMergeArgs {
    pub admin: bool,
    #[clic(short = 'A')]
    pub author_email: Option<String>,
    pub auto: bool,
    #[clic(short = 'b')]
    pub body: Option<String>,
    #[clic(short = 'F', value_hint = "path")]
    pub body_file: Option<clic::Path>,
    #[clic(short = 'd')]
    pub delete_branch: bool,
    pub disable_auto: bool,
    pub match_head_commit: Option<String>,
    #[clic(short = 'm')]
    pub merge: bool,
    #[clic(short = 'r')]
    pub rebase: bool,
    #[clic(short = 's')]
    pub squash: bool,
    #[clic(short = 't')]
    pub subject: Option<String>,
    #[clic(positional)]
    pub target: Option<String>,
}

/// `gh pr` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum PrCmd {
    /// Check out a pull request in git
    Checkout {
        #[clic(short = 'b')]
        branch: Option<String>,
        detach: bool,
        #[clic(short = 'f')]
        force: bool,
        recurse_submodules: bool,
        #[clic(positional, non_empty)]
        target: String,
    },
    /// Show CI status for a single pull request
    Checks {
        fail_fast: bool,
        #[clic(short = 'i', default = 10)]
        interval: u32,
        required: bool,
        watch: bool,
        #[clic(short = 'w')]
        web: bool,
        #[clic(positional)]
        target: Option<String>,
    },
    /// Close a pull request
    Close {
        #[clic(short = 'c')]
        comment: Option<String>,
        #[clic(short = 'd')]
        delete_branch: bool,
        #[clic(positional, non_empty)]
        target: String,
    },
    /// Add a comment to a pull request
    Comment {
        #[clic(short = 'b')]
        body: Option<String>,
        #[clic(short = 'F', value_hint = "path")]
        body_file: Option<clic::Path>,
        edit_last: bool,
        #[clic(short = 'e')]
        editor: bool,
        #[clic(short = 'w')]
        web: bool,
        #[clic(positional)]
        target: Option<String>,
    },
    /// Open a new pull request
    #[clic(alias = "new")]
    Create(Box<PrCreateArgs>),
    /// View changes in a pull request
    Diff {
        name_only: bool,
        patch: bool,
        #[clic(short = 'w')]
        web: bool,
        #[clic(positional)]
        target: Option<String>,
    },
    /// Edit a pull request
    Edit(Box<PrEditArgs>),
    /// List pull requests in a repository
    #[clic(alias = "ls")]
    List(Box<PrListArgs>),
    /// Lock pull request conversation
    Lock {
        #[clic(short = 'r')]
        reason: Option<String>,
        #[clic(positional, non_empty)]
        target: String,
    },
    /// Merge a pull request
    Merge(Box<PrMergeArgs>),
    /// Mark a pull request as ready for review
    Ready {
        undo: bool,
        #[clic(positional)]
        target: Option<String>,
    },
    /// Reopen a pull request
    Reopen {
        #[clic(short = 'c')]
        comment: Option<String>,
        #[clic(positional, non_empty)]
        target: String,
    },
    /// Add a review to a pull request
    Review {
        #[clic(short = 'a')]
        approve: bool,
        #[clic(short = 'b')]
        body: Option<String>,
        #[clic(short = 'F', value_hint = "path")]
        body_file: Option<clic::Path>,
        #[clic(short = 'c')]
        comment: bool,
        #[clic(short = 'r')]
        request_changes: bool,
        #[clic(positional)]
        target: Option<String>,
    },
    /// Show status of relevant pull requests
    Status {
        #[clic(flatten)]
        query: JsonQueryOpts,
        #[clic(short = 'c')]
        conflict_status: bool,
    },
    /// Unlock pull request conversation
    Unlock {
        #[clic(positional, non_empty)]
        target: String,
    },
    /// View a pull request
    View {
        #[clic(flatten)]
        query: JsonQueryOpts,
        #[clic(short = 'c')]
        comments: bool,
        #[clic(short = 'w')]
        web: bool,
        #[clic(positional)]
        target: Option<String>,
    },
}

/// `gh project` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum ProjectCmd {
    /// Close a project
    Close {
        owner: Option<String>,
        undo: bool,
        #[clic(positional)]
        number: Option<u32>,
    },
    /// Copy a project
    Copy {
        drafts: bool,
        source_owner: Option<String>,
        target_owner: Option<String>,
        title: Option<String>,
        #[clic(positional)]
        number: Option<u32>,
    },
    /// Create a project
    Create {
        owner: Option<String>,
        title: Option<String>,
    },
    /// Delete a project
    Delete {
        owner: Option<String>,
        #[clic(positional)]
        number: Option<u32>,
    },
    /// Edit a project
    Edit {
        #[clic(short = 'd')]
        description: Option<String>,
        owner: Option<String>,
        readme: Option<String>,
        title: Option<String>,
        visibility: Option<String>,
        #[clic(positional)]
        number: Option<u32>,
    },
    /// Create a field in a project
    FieldCreate {
        data_type: Option<String>,
        name: Option<String>,
        owner: Option<String>,
        #[clic(default)]
        single_select_options: Vec<String>,
        #[clic(positional)]
        number: Option<u32>,
    },
    /// Delete a field in a project
    FieldDelete { id: String },
    /// List the fields in a project
    FieldList {
        #[clic(short = 'L', default = 30)]
        limit: u16,
        owner: Option<String>,
        #[clic(positional)]
        number: Option<u32>,
    },
    /// Add a pull request or an issue to a project
    ItemAdd {
        owner: Option<String>,
        url: Option<String>,
        #[clic(positional)]
        number: Option<u32>,
    },
    /// Archive an item in a project
    ItemArchive {
        id: String,
        owner: Option<String>,
        undo: bool,
        #[clic(positional)]
        number: Option<u32>,
    },
    /// Create a draft issue item in a project
    ItemCreate {
        body: Option<String>,
        owner: Option<String>,
        title: Option<String>,
        #[clic(positional)]
        number: Option<u32>,
    },
    /// Delete an item from a project by ID
    ItemDelete {
        id: String,
        owner: Option<String>,
        #[clic(positional)]
        number: Option<u32>,
    },
    /// Edit an item in a project
    ItemEdit {
        body: Option<String>,
        clear: bool,
        date: Option<String>,
        field_id: Option<String>,
        id: String,
        iteration_id: Option<String>,
        number_val: Option<f64>,
        project_id: Option<String>,
        single_select_option_id: Option<String>,
        text: Option<String>,
        title: Option<String>,
    },
    /// List the items in a project
    ItemList {
        #[clic(short = 'L', default = 30)]
        limit: u16,
        owner: Option<String>,
        #[clic(positional)]
        number: Option<u32>,
    },
    /// Link a project to a repository or a team
    Link {
        owner: Option<String>,
        team: Option<String>,
        #[clic(positional)]
        number: Option<u32>,
    },
    /// List the projects for an owner
    #[clic(alias = "ls")]
    List {
        closed: bool,
        #[clic(short = 'L', default = 30)]
        limit: u16,
        owner: Option<String>,
        #[clic(short = 'w')]
        web: bool,
    },
    /// Mark a project as a template
    MarkTemplate {
        owner: Option<String>,
        undo: bool,
        #[clic(positional)]
        number: Option<u32>,
    },
    /// Unlink a project from a repository or a team
    Unlink {
        owner: Option<String>,
        team: Option<String>,
        #[clic(positional)]
        number: Option<u32>,
    },
    /// View a project
    View {
        owner: Option<String>,
        #[clic(short = 'w')]
        web: bool,
        #[clic(positional)]
        number: Option<u32>,
    },
}

/// Options for `gh release create`.
#[derive(Debug, PartialEq, Clic)]
pub struct ReleaseCreateArgs {
    pub discussion_category: Option<String>,
    #[clic(short = 'd')]
    pub draft: bool,
    pub generate_notes: bool,
    pub latest: Option<bool>,
    #[clic(short = 'n')]
    pub notes: Option<String>,
    #[clic(short = 'F', value_hint = "path")]
    pub notes_file: Option<clic::Path>,
    pub notes_from_tag: bool,
    pub notes_start_tag: Option<String>,
    #[clic(short = 'p')]
    pub prerelease: bool,
    pub target: Option<String>,
    #[clic(short = 't')]
    pub title: Option<String>,
    pub verify_tag: bool,
    #[clic(positional)]
    pub tag: Option<String>,
    #[clic(positional, default)]
    pub files: Vec<String>,
}

/// `gh release` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum ReleaseCmd {
    /// Create a new release
    #[clic(alias = "new")]
    Create(Box<ReleaseCreateArgs>),
    /// Delete a release
    Delete {
        cleanup_tag: bool,
        #[clic(short = 'y')]
        yes: bool,
        #[clic(positional, non_empty)]
        tag: String,
    },
    /// Delete an asset from a release
    DeleteAsset {
        #[clic(short = 'y')]
        yes: bool,
        #[clic(positional, non_empty)]
        tag: String,
        #[clic(positional, non_empty)]
        asset_name: String,
    },
    /// Download release assets
    Download {
        #[clic(short = 'A')]
        archive: Option<String>,
        clobber: bool,
        #[clic(short = 'D', value_hint = "dir")]
        dir: Option<clic::Path>,
        #[clic(short = 'O', value_hint = "path")]
        output: Option<clic::Path>,
        #[clic(short = 'p', default)]
        pattern: Vec<String>,
        skip_existing: bool,
        #[clic(positional)]
        tag: Option<String>,
    },
    /// Edit a release
    Edit {
        discussion_category: Option<String>,
        draft: Option<bool>,
        latest: Option<bool>,
        #[clic(short = 'n')]
        notes: Option<String>,
        #[clic(short = 'F', value_hint = "path")]
        notes_file: Option<clic::Path>,
        prerelease: Option<bool>,
        tag: Option<String>,
        target: Option<String>,
        #[clic(short = 't')]
        title: Option<String>,
        verify_tag: bool,
        #[clic(positional, non_empty)]
        release_tag: String,
    },
    /// List releases in a repository
    #[clic(alias = "ls")]
    List {
        #[clic(flatten)]
        query: JsonQueryOpts,
        exclude_drafts: bool,
        exclude_pre_releases: bool,
        #[clic(short = 'L', default = 30)]
        limit: u16,
        #[clic(short = 'O')]
        order: Option<String>,
    },
    /// Upload assets to a release
    Upload {
        clobber: bool,
        #[clic(positional, non_empty)]
        tag: String,
        #[clic(positional, non_empty)]
        files: Vec<String>,
    },
    /// Verify the attestation for a release
    Verify {
        #[clic(positional)]
        tag: Option<String>,
    },
    /// Verify that a given asset originated from a release
    VerifyAsset {
        #[clic(positional, non_empty)]
        tag: String,
        #[clic(positional, non_empty)]
        file: clic::Path,
    },
    /// View information about a release
    View {
        #[clic(flatten)]
        query: JsonQueryOpts,
        #[clic(short = 'w')]
        web: bool,
        #[clic(positional)]
        tag: Option<String>,
    },
}

/// `gh repo autolink` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum RepoAutolinkCmd {
    /// Create a new autolink reference
    Create {
        #[clic(short = 'a')]
        alphanumeric: bool,
        #[clic(positional, non_empty)]
        key_prefix: String,
        #[clic(positional, non_empty)]
        url_template: String,
    },
    /// Delete an autolink reference
    Delete {
        yes: bool,
        #[clic(positional, non_empty)]
        id: String,
    },
    /// List autolink references
    #[clic(alias = "ls")]
    List {
        #[clic(flatten)]
        query: JsonQueryOpts,
        #[clic(short = 'w')]
        web: bool,
    },
    /// View an autolink reference
    View {
        #[clic(flatten)]
        query: JsonQueryOpts,
        #[clic(positional, non_empty)]
        id: String,
    },
}

/// `gh repo deploy-key` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum RepoDeployKeyCmd {
    /// Add a deploy key to a GitHub repository
    Add {
        #[clic(short = 'w')]
        allow_write: bool,
        #[clic(short = 't')]
        title: Option<String>,
        #[clic(positional, value_hint = "path")]
        key_file: clic::Path,
    },
    /// Delete a deploy key from a GitHub repository
    Delete {
        #[clic(positional, non_empty)]
        key_id: String,
    },
    /// List deploy keys in a GitHub repository
    #[clic(alias = "ls")]
    List,
}

/// `gh repo gitignore` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum RepoGitignoreCmd {
    /// List available repository gitignore templates
    #[clic(alias = "ls")]
    List,
    /// View an available repository gitignore template
    View {
        #[clic(positional, non_empty)]
        template: String,
    },
}

/// `gh repo license` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum RepoLicenseCmd {
    /// List common repository licenses
    #[clic(alias = "ls")]
    List,
    /// View a specific repository license
    View {
        #[clic(short = 'w')]
        web: bool,
        #[clic(positional, non_empty)]
        license: String,
    },
}

/// Options for `gh repo create`.
#[derive(Debug, PartialEq, Clic)]
pub struct RepoCreateArgs {
    pub add_readme: bool,
    #[clic(short = 'c')]
    pub clone: bool,
    #[clic(short = 'd')]
    pub description: Option<String>,
    pub disable_issues: bool,
    pub disable_wiki: bool,
    #[clic(short = 'g')]
    pub gitignore: Option<String>,
    #[clic(short = 'h')]
    pub homepage: Option<String>,
    pub include_all_branches: bool,
    pub internal: bool,
    #[clic(short = 'l')]
    pub license: Option<String>,
    pub private: bool,
    pub public: bool,
    pub push: bool,
    #[clic(short = 'r')]
    pub remote: Option<String>,
    #[clic(short = 's', value_hint = "dir")]
    pub source: Option<clic::Path>,
    #[clic(short = 't')]
    pub team: Option<String>,
    #[clic(short = 'p')]
    pub template: Option<String>,
    #[clic(positional)]
    pub name: Option<String>,
}

/// Options for `gh repo edit`.
#[derive(Debug, PartialEq, Clic)]
pub struct RepoEditArgs {
    #[clic(default)]
    pub add_topic: Vec<String>,
    pub allow_forking: Option<bool>,
    pub allow_update_branch: Option<bool>,
    pub default_branch: Option<String>,
    pub delete_branch_on_merge: Option<bool>,
    #[clic(short = 'd')]
    pub description: Option<String>,
    pub enable_auto_merge: Option<bool>,
    pub enable_discussions: Option<bool>,
    pub enable_issues: Option<bool>,
    pub enable_merge_commit: Option<bool>,
    pub enable_projects: Option<bool>,
    pub enable_rebase_merge: Option<bool>,
    pub enable_squash_merge: Option<bool>,
    pub enable_wiki: Option<bool>,
    #[clic(short = 'h')]
    pub homepage: Option<String>,
    #[clic(default)]
    pub remove_topic: Vec<String>,
    pub template: Option<bool>,
    pub visibility: Option<String>,
    #[clic(positional)]
    pub repository: Option<String>,
}

/// `gh repo` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum RepoCmd {
    /// Archive a repository
    Archive {
        #[clic(short = 'y')]
        yes: bool,
        #[clic(positional)]
        repository: Option<String>,
    },
    /// Manage autolink references
    Autolink {
        #[clic(subcommand)]
        action: RepoAutolinkCmd,
    },
    /// Clone a repository locally
    Clone {
        #[clic(short = 'u')]
        upstream_remote_name: Option<String>,
        #[clic(positional, non_empty)]
        repository: String,
        #[clic(positional, value_hint = "dir")]
        directory: Option<clic::Path>,
        #[clic(positional, last, default)]
        gitflags: Vec<String>,
    },
    /// Create a new repository
    #[clic(alias = "new")]
    Create(Box<RepoCreateArgs>),
    /// Delete a repository
    Delete {
        yes: bool,
        #[clic(positional)]
        repository: Option<String>,
    },
    /// Manage deploy keys in a repository
    DeployKey {
        #[clic(subcommand)]
        action: RepoDeployKeyCmd,
    },
    /// Edit repository settings
    Edit(Box<RepoEditArgs>),
    /// Create a fork of a repository
    Fork {
        clone: bool,
        default_branch_only: bool,
        fork_name: Option<String>,
        org: Option<String>,
        remote: bool,
        remote_name: Option<String>,
        #[clic(positional)]
        repository: Option<String>,
        #[clic(positional, last, default)]
        gitflags: Vec<String>,
    },
    /// List and view available repository gitignore templates
    Gitignore {
        #[clic(subcommand)]
        action: RepoGitignoreCmd,
    },
    /// Explore repository licenses
    License {
        #[clic(subcommand)]
        action: RepoLicenseCmd,
    },
    /// List repositories owned by user or organization
    #[clic(alias = "ls")]
    List {
        #[clic(flatten)]
        query: JsonQueryOpts,
        #[clic(negate_long = "no-archived")]
        archived: bool,
        fork: bool,
        #[clic(short = 'l')]
        language: Option<String>,
        #[clic(short = 'L', default = 30)]
        limit: u16,
        source: bool,
        #[clic(default)]
        topic: Vec<String>,
        visibility: Option<String>,
        #[clic(positional)]
        owner: Option<String>,
    },
    /// Rename a repository
    Rename {
        #[clic(short = 'y')]
        yes: bool,
        #[clic(positional)]
        new_name: Option<String>,
    },
    /// Configure default repository for this directory
    SetDefault {
        unset_default: bool,
        view: bool,
        #[clic(positional)]
        repository: Option<String>,
    },
    /// Sync a repository
    Sync {
        #[clic(short = 'b')]
        branch: Option<String>,
        force: bool,
        #[clic(short = 's')]
        source: Option<String>,
        #[clic(positional)]
        destination_repo: Option<String>,
    },
    /// Unarchive a repository
    Unarchive {
        #[clic(short = 'y')]
        yes: bool,
        #[clic(positional)]
        repository: Option<String>,
    },
    /// View a repository
    View {
        #[clic(flatten)]
        query: JsonQueryOpts,
        #[clic(short = 'b')]
        branch: Option<String>,
        #[clic(short = 'w')]
        web: bool,
        #[clic(positional)]
        repository: Option<String>,
    },
}

/// `gh run` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum RunCmd {
    /// Cancel a workflow run
    Cancel {
        #[clic(positional)]
        run_id: Option<String>,
    },
    /// Delete a workflow run
    Delete {
        #[clic(positional)]
        run_id: Option<String>,
    },
    /// Download artifacts generated by a workflow run
    Download {
        #[clic(short = 'D', value_hint = "dir")]
        dir: Option<clic::Path>,
        #[clic(short = 'n', default)]
        name: Vec<String>,
        #[clic(short = 'p', default)]
        pattern: Vec<String>,
        #[clic(positional)]
        run_id: Option<String>,
    },
    /// List recent workflow runs
    #[clic(alias = "ls")]
    List {
        #[clic(flatten)]
        query: JsonQueryOpts,
        #[clic(short = 'b')]
        branch: Option<String>,
        #[clic(short = 'c')]
        commit: Option<String>,
        created: Option<String>,
        #[clic(short = 'e')]
        event: Option<String>,
        #[clic(short = 'L', default = 20)]
        limit: u16,
        #[clic(short = 's')]
        status: Option<String>,
        #[clic(short = 'u')]
        user: Option<String>,
        #[clic(short = 'w')]
        workflow: Option<String>,
    },
    /// Rerun a run
    Rerun {
        #[clic(short = 'd')]
        debug: bool,
        failed: bool,
        #[clic(short = 'j')]
        job: Option<String>,
        #[clic(positional)]
        run_id: Option<String>,
    },
    /// View a summary of a workflow run
    View {
        #[clic(flatten)]
        query: JsonQueryOpts,
        #[clic(short = 'a')]
        attempt: Option<u32>,
        exit_status: bool,
        #[clic(short = 'j')]
        job: Option<String>,
        log: bool,
        log_failed: bool,
        #[clic(short = 'v')]
        verbose: bool,
        #[clic(short = 'w')]
        web: bool,
        #[clic(positional)]
        run_id: Option<String>,
    },
    /// Watch a run until it completes, showing its progress
    Watch {
        exit_status: bool,
        #[clic(short = 'i', default = 3)]
        interval: u32,
        #[clic(positional)]
        run_id: Option<String>,
    },
}

/// `gh workflow` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum WorkflowCmd {
    /// Disable a workflow
    Disable {
        #[clic(positional)]
        workflow: Option<String>,
    },
    /// Enable a workflow
    Enable {
        #[clic(positional)]
        workflow: Option<String>,
    },
    /// List workflows
    #[clic(alias = "ls")]
    List {
        #[clic(flatten)]
        query: JsonQueryOpts,
        #[clic(short = 'a')]
        all: bool,
        #[clic(short = 'L', default = 50)]
        limit: u16,
    },
    /// Run a workflow by creating a workflow_dispatch event
    Run {
        #[clic(short = 'F', default)]
        field: Vec<String>,
        json: bool,
        #[clic(short = 'f', default)]
        raw_field: Vec<String>,
        #[clic(short = 'r', long = "ref")]
        ref_name: Option<String>,
        #[clic(positional)]
        workflow: Option<String>,
    },
    /// View the summary of a workflow
    View {
        #[clic(short = 'r', long = "ref")]
        ref_name: Option<String>,
        #[clic(short = 'w')]
        web: bool,
        #[clic(short = 'y')]
        yaml: bool,
        #[clic(positional)]
        workflow: Option<String>,
    },
}

/// `gh alias` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum AliasCmd {
    /// Delete set aliases
    Delete {
        all: bool,
        #[clic(positional)]
        alias: Option<String>,
    },
    /// Import aliases from a YAML file
    Import {
        clobber: bool,
        #[clic(positional, value_hint = "path")]
        filename: Option<clic::Path>,
    },
    /// List your aliases
    #[clic(alias = "ls")]
    List,
    /// Create a shortcut for a gh command
    Set {
        clobber: bool,
        #[clic(short = 's')]
        shell: bool,
        #[clic(positional, non_empty)]
        alias: String,
        #[clic(positional, non_empty)]
        expansion: String,
    },
}

/// `gh config` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum GhConfigCmd {
    /// Clear the cli cache
    ClearCache,
    /// Print the value of a given configuration key
    Get {
        #[clic(short = 'h')]
        host: Option<String>,
        #[clic(positional, non_empty)]
        key: String,
    },
    /// Print a list of configuration keys and values
    #[clic(alias = "ls")]
    List {
        #[clic(short = 'h')]
        host: Option<String>,
    },
    /// Update configuration with a value for the given key
    Set {
        #[clic(short = 'h')]
        host: Option<String>,
        #[clic(positional, non_empty)]
        key: String,
        #[clic(positional, non_empty)]
        value: String,
    },
}

/// `gh extension` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum ExtensionCmd {
    /// Enter a UI for browsing, adding, and removing extensions
    Browse {
        debug: bool,
        #[clic(short = 's')]
        single_column: bool,
    },
    /// Create a new extension
    Create {
        precompiled: Option<String>,
        #[clic(positional)]
        name: Option<String>,
    },
    /// Execute an installed extension
    Exec {
        #[clic(positional, non_empty)]
        name: String,
        #[clic(positional, trailing, default)]
        args: Vec<String>,
    },
    /// Install a gh extension from a repository
    Install {
        force: bool,
        pin: Option<String>,
        #[clic(positional, non_empty)]
        repository: String,
    },
    /// List installed extension commands
    #[clic(alias = "ls")]
    List,
    /// Remove an installed extension
    Remove {
        #[clic(positional, non_empty)]
        name: String,
    },
    /// Search extensions to the GitHub CLI
    Search {
        #[clic(flatten)]
        query: JsonQueryOpts,
        #[clic(default)]
        license: Vec<String>,
        #[clic(short = 'L', default = 30)]
        limit: u16,
        order: Option<String>,
        #[clic(default)]
        owner: Vec<String>,
        sort: Option<String>,
        #[clic(short = 'w')]
        web: bool,
        #[clic(positional, default)]
        terms: Vec<String>,
    },
    /// Upgrade installed extensions
    Upgrade {
        all: bool,
        dry_run: bool,
        force: bool,
        #[clic(positional)]
        name: Option<String>,
    },
}

/// `gh gpg-key` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum GpgKeyCmd {
    /// Add a GPG key to your GitHub account
    Add {
        #[clic(short = 't')]
        title: Option<String>,
        #[clic(positional, value_hint = "path")]
        key_file: Option<clic::Path>,
    },
    /// Delete a GPG key from your GitHub account
    Delete {
        #[clic(short = 'y')]
        yes: bool,
        #[clic(positional, non_empty)]
        key_id: String,
    },
    /// Lists GPG keys in your GitHub account
    #[clic(alias = "ls")]
    List,
}

/// `gh label` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum LabelCmd {
    /// Clone labels from one repository to another
    Clone {
        #[clic(short = 'f')]
        force: bool,
        #[clic(positional, non_empty)]
        source_repository: String,
    },
    /// Create a new label
    Create {
        #[clic(short = 'c')]
        label_color: Option<String>,
        #[clic(short = 'd')]
        description: Option<String>,
        #[clic(short = 'f')]
        force: bool,
        #[clic(positional, non_empty)]
        name: String,
    },
    /// Delete a label from a repository
    Delete {
        yes: bool,
        #[clic(positional, non_empty)]
        name: String,
    },
    /// Edit a label
    Edit {
        #[clic(short = 'c')]
        label_color: Option<String>,
        #[clic(short = 'd')]
        description: Option<String>,
        #[clic(short = 'n')]
        name: Option<String>,
        #[clic(positional, non_empty)]
        label: String,
    },
    /// List labels in a repository
    #[clic(alias = "ls")]
    List {
        #[clic(flatten)]
        query: JsonQueryOpts,
        #[clic(short = 'L', default = 30)]
        limit: u16,
        order: Option<String>,
        #[clic(short = 'S')]
        search: Option<String>,
        sort: Option<String>,
        #[clic(short = 'w')]
        web: bool,
    },
}

/// `gh ruleset` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum RulesetCmd {
    /// View rules that would apply to a given branch
    Check {
        default: bool,
        #[clic(short = 'w')]
        web: bool,
        #[clic(positional)]
        branch: Option<String>,
    },
    /// List rulesets for a repository or organization
    #[clic(alias = "ls")]
    List {
        #[clic(short = 'L', default = 30)]
        limit: u16,
        #[clic(short = 'o')]
        org: Option<String>,
        #[clic(short = 'p', default = true)]
        parents: bool,
        #[clic(short = 'w')]
        web: bool,
    },
    /// View information about a ruleset
    View {
        #[clic(short = 'o')]
        org: Option<String>,
        #[clic(short = 'p', default = true)]
        parents: bool,
        #[clic(short = 'w')]
        web: bool,
        #[clic(positional)]
        ruleset_id: Option<String>,
    },
}

/// Shared options for `gh search issues` and `gh search prs`.
#[derive(Debug, PartialEq, Clic)]
pub struct SearchIssueCommon {
    #[clic(flatten)]
    pub query: JsonQueryOpts,
    pub app: Option<String>,
    pub archived: Option<bool>,
    pub assignee: Option<String>,
    pub author: Option<String>,
    pub closed: Option<String>,
    pub commenter: Option<String>,
    pub comments: Option<String>,
    pub created: Option<String>,
    pub interactions: Option<String>,
    pub involves: Option<String>,
    #[clic(default)]
    pub label: Vec<String>,
    pub language: Option<String>,
    #[clic(short = 'L', default = 30)]
    pub limit: u16,
    pub locked: bool,
    #[clic(default)]
    pub r#match: Vec<String>,
    pub mentions: Option<String>,
    pub milestone: Option<String>,
    #[clic(no_negate)]
    pub no_assignee: bool,
    #[clic(no_negate)]
    pub no_label: bool,
    #[clic(no_negate)]
    pub no_milestone: bool,
    #[clic(no_negate)]
    pub no_project: bool,
    pub order: Option<String>,
    #[clic(default)]
    pub owner: Vec<String>,
    pub project: Option<String>,
    pub reactions: Option<String>,
    pub sort: Option<String>,
    pub state: Option<String>,
    pub team_mentions: Option<String>,
    pub updated: Option<String>,
    #[clic(default)]
    pub visibility: Vec<String>,
    #[clic(short = 'w')]
    pub web: bool,
}

/// Options for `gh search issues`.
#[derive(Debug, PartialEq, Clic)]
pub struct SearchIssuesArgs {
    #[clic(flatten)]
    pub common: SearchIssueCommon,
    pub include_prs: bool,
    #[clic(positional, default)]
    pub terms: Vec<String>,
}

/// Options for `gh search prs`.
#[derive(Debug, PartialEq, Clic)]
pub struct SearchPrsArgs {
    #[clic(flatten)]
    pub common: SearchIssueCommon,
    #[clic(short = 'B')]
    pub base: Option<String>,
    pub checks: Option<String>,
    pub draft: bool,
    #[clic(short = 'H')]
    pub head: Option<String>,
    pub merged: bool,
    pub merged_at: Option<String>,
    pub review: Option<String>,
    pub review_requested: Option<String>,
    pub reviewed_by: Option<String>,
    #[clic(positional, default)]
    pub terms: Vec<String>,
}

/// Options for `gh search code`.
#[derive(Debug, PartialEq, Clic)]
pub struct SearchCodeArgs {
    #[clic(flatten)]
    pub query: JsonQueryOpts,
    pub extension: Option<String>,
    pub filename: Option<String>,
    pub language: Option<String>,
    #[clic(short = 'L', default = 30)]
    pub limit: u16,
    #[clic(default)]
    pub r#match: Vec<String>,
    #[clic(default)]
    pub owner: Vec<String>,
    pub size: Option<String>,
    #[clic(short = 'w')]
    pub web: bool,
    #[clic(positional, default)]
    pub terms: Vec<String>,
}

/// Options for `gh search commits`.
#[derive(Debug, PartialEq, Clic)]
pub struct SearchCommitsArgs {
    #[clic(flatten)]
    pub query: JsonQueryOpts,
    pub author: Option<String>,
    pub author_date: Option<String>,
    pub author_email: Option<String>,
    pub author_name: Option<String>,
    pub committer: Option<String>,
    pub committer_date: Option<String>,
    pub committer_email: Option<String>,
    pub committer_name: Option<String>,
    pub hash: Option<String>,
    #[clic(short = 'L', default = 30)]
    pub limit: u16,
    pub merge: bool,
    pub order: Option<String>,
    #[clic(default)]
    pub owner: Vec<String>,
    pub parent: Option<String>,
    pub sort: Option<String>,
    pub tree: Option<String>,
    #[clic(default)]
    pub visibility: Vec<String>,
    #[clic(short = 'w')]
    pub web: bool,
    #[clic(positional, default)]
    pub terms: Vec<String>,
}

/// Options for `gh search repos`.
#[derive(Debug, PartialEq, Clic)]
pub struct SearchReposArgs {
    #[clic(flatten)]
    pub query: JsonQueryOpts,
    pub archived: Option<bool>,
    pub created: Option<String>,
    pub followers: Option<String>,
    pub forks: Option<String>,
    pub good_first_issues: Option<String>,
    pub help_wanted_issues: Option<String>,
    pub include_forks: Option<String>,
    pub language: Option<String>,
    #[clic(default)]
    pub license: Vec<String>,
    #[clic(short = 'L', default = 30)]
    pub limit: u16,
    #[clic(default)]
    pub r#match: Vec<String>,
    pub number_topics: Option<String>,
    pub order: Option<String>,
    #[clic(default)]
    pub owner: Vec<String>,
    pub size: Option<String>,
    pub sort: Option<String>,
    pub stars: Option<String>,
    #[clic(default)]
    pub topic: Vec<String>,
    pub updated: Option<String>,
    #[clic(default)]
    pub visibility: Vec<String>,
    #[clic(short = 'w')]
    pub web: bool,
    #[clic(positional, default)]
    pub terms: Vec<String>,
}

/// `gh search` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum SearchCmd {
    /// Search within code
    Code(Box<SearchCodeArgs>),
    /// Search for commits
    Commits(Box<SearchCommitsArgs>),
    /// Search for issues
    Issues(Box<SearchIssuesArgs>),
    /// Search for pull requests
    Prs(Box<SearchPrsArgs>),
    /// Search for repositories
    Repos(Box<SearchReposArgs>),
}

/// `gh secret` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum SecretCmd {
    /// Delete secrets
    #[clic(alias = "remove")]
    Delete {
        #[clic(short = 'a')]
        app: Option<String>,
        #[clic(short = 'e')]
        env: Option<String>,
        #[clic(short = 'o')]
        org: Option<String>,
        #[clic(short = 'u')]
        user: bool,
        #[clic(positional, non_empty)]
        secret_name: String,
    },
    /// List secrets
    #[clic(alias = "ls")]
    List {
        #[clic(flatten)]
        query: JsonQueryOpts,
        #[clic(short = 'a')]
        app: Option<String>,
        #[clic(short = 'e')]
        env: Option<String>,
        #[clic(short = 'o')]
        org: Option<String>,
        #[clic(short = 'u')]
        user: bool,
    },
    /// Create or update secrets
    Set {
        #[clic(short = 'a')]
        app: Option<String>,
        #[clic(short = 'b')]
        body: Option<String>,
        #[clic(short = 'e')]
        env: Option<String>,
        #[clic(short = 'f', value_hint = "path")]
        env_file: Option<clic::Path>,
        #[clic(no_negate)]
        no_store: bool,
        #[clic(short = 'o')]
        org: Option<String>,
        #[clic(short = 'r', delimiter = ',', default)]
        repos: Vec<String>,
        #[clic(short = 'u')]
        user: bool,
        #[clic(short = 'v')]
        visibility: Option<String>,
        #[clic(positional, non_empty)]
        secret_name: String,
    },
}

/// `gh ssh-key` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum SshKeyCmd {
    /// Add an SSH key to your GitHub account
    Add {
        #[clic(short = 't')]
        title: Option<String>,
        #[clic(long = "type")]
        key_type: Option<String>,
        #[clic(positional, value_hint = "path")]
        key_file: Option<clic::Path>,
    },
    /// Delete an SSH key from your GitHub account
    Delete {
        #[clic(short = 'y')]
        yes: bool,
        #[clic(positional, non_empty)]
        id: String,
    },
    /// Lists SSH keys in your GitHub account
    #[clic(alias = "ls")]
    List,
}

/// `gh variable` subcommands.
#[derive(Debug, PartialEq, Clic)]
pub enum VariableCmd {
    /// Delete variables
    #[clic(alias = "remove")]
    Delete {
        #[clic(short = 'e')]
        env: Option<String>,
        #[clic(short = 'o')]
        org: Option<String>,
        #[clic(positional, non_empty)]
        variable_name: String,
    },
    /// Get variables
    Get {
        #[clic(flatten)]
        query: JsonQueryOpts,
        #[clic(short = 'e')]
        env: Option<String>,
        #[clic(short = 'o')]
        org: Option<String>,
        #[clic(positional, non_empty)]
        variable_name: String,
    },
    /// List variables
    #[clic(alias = "ls")]
    List {
        #[clic(flatten)]
        query: JsonQueryOpts,
        #[clic(short = 'e')]
        env: Option<String>,
        #[clic(short = 'o')]
        org: Option<String>,
    },
    /// Create or update variables
    Set {
        #[clic(short = 'b')]
        body: Option<String>,
        #[clic(short = 'e')]
        env: Option<String>,
        #[clic(short = 'f', value_hint = "path")]
        env_file: Option<clic::Path>,
        #[clic(short = 'o')]
        org: Option<String>,
        #[clic(short = 'r', delimiter = ',', default)]
        repos: Vec<String>,
        #[clic(short = 'v')]
        visibility: Option<String>,
        #[clic(positional, non_empty)]
        variable_name: String,
    },
}

/// Top-level `gh` command groups, hidden debugger, and external extensions.
#[derive(Debug, PartialEq, Clic)]
pub enum GhCommand {
    /// Authenticate gh and git with GitHub
    Auth {
        #[clic(subcommand)]
        action: AuthCmd,
    },
    /// Open the repository in the browser
    Browse(Box<BrowseArgs>),
    /// Manage GitHub Actions caches
    Cache {
        #[clic(subcommand)]
        action: CacheCmd,
    },
    /// Connect to and manage codespaces
    #[clic(alias = "cs")]
    Codespace {
        #[clic(subcommand)]
        action: CodespaceCmd,
    },
    /// Manage gists
    Gist {
        #[clic(subcommand)]
        action: GistCmd,
    },
    /// Manage issues
    Issue {
        #[clic(subcommand)]
        action: IssueCmd,
    },
    /// Manage organizations
    Org {
        #[clic(subcommand)]
        action: OrgCmd,
    },
    /// Manage pull requests
    #[clic(
        remap("create.draft" => "pr-draft", hidden),
        remap("list.limit" => "max-prs", deprecated = "use `gh pr list --limit`")
    )]
    Pr {
        #[clic(subcommand)]
        action: PrCmd,
    },
    /// Work with GitHub Projects
    Project {
        #[clic(subcommand)]
        action: ProjectCmd,
    },
    /// Manage releases
    Release {
        #[clic(subcommand)]
        action: ReleaseCmd,
    },
    /// Manage repositories
    Repo {
        #[clic(subcommand)]
        action: RepoCmd,
    },
    /// View details about workflow runs
    Run {
        #[clic(subcommand)]
        action: RunCmd,
    },
    /// View details about GitHub Actions workflows
    Workflow {
        #[clic(subcommand)]
        action: WorkflowCmd,
    },
    /// Create command shortcuts
    Alias {
        #[clic(subcommand)]
        action: AliasCmd,
    },
    /// Make an authenticated GitHub API request
    Api(Box<ApiArgs>),
    /// Generate shell completion scripts
    Completion {
        #[clic(short = 's')]
        shell: GhShell,
    },
    /// Manage configuration for gh
    Config {
        #[clic(subcommand)]
        action: GhConfigCmd,
    },
    /// Manage gh extensions
    #[clic(alias = "extensions", alias = "ext")]
    Extension {
        #[clic(subcommand)]
        action: ExtensionCmd,
    },
    /// Manage GPG keys
    GpgKey {
        #[clic(subcommand)]
        action: GpgKeyCmd,
    },
    /// Manage labels
    Label {
        #[clic(subcommand)]
        action: LabelCmd,
    },
    /// View info about repo rulesets
    #[clic(alias = "rs")]
    Ruleset {
        #[clic(subcommand)]
        action: RulesetCmd,
    },
    /// Search for repositories, issues, and pull requests
    Search {
        #[clic(subcommand)]
        action: SearchCmd,
    },
    /// Manage GitHub secrets
    Secret {
        #[clic(subcommand)]
        action: SecretCmd,
    },
    /// Manage SSH keys
    SshKey {
        #[clic(subcommand)]
        action: SshKeyCmd,
    },
    /// Print status of relevant issues and pull requests
    #[clic(default)]
    Status(Box<StatusArgs>),
    /// Manage GitHub Actions variables
    Variable {
        #[clic(subcommand)]
        action: VariableCmd,
    },
    /// Internal API debugger omitted from help and completions
    #[clic(hidden)]
    DebugApi {
        #[clic(positional, non_empty)]
        endpoint: String,
    },
    /// Forward unknown subcommands to `gh-*` extensions
    #[clic(external)]
    External(Vec<OsString>),
}

/// Forge workflow CLI modeled after `gh`.
#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "gh",
    version = "2.62.0",
    interactive,
    meta(short_config = false, short_help = false, short_version = false)
)]
pub struct GhCli {
    #[clic(flatten)]
    pub format: Format,
    #[clic(flatten)]
    pub color: Color,
    #[clic(env = "GH_TOKEN", allow_cli)]
    pub token: Option<Secret<String>>,
    #[clic(short = 'R', long = "repo")]
    pub target_repo: Option<String>,
    #[clic(subcommand)]
    pub cmd: GhCommand,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::famous_clis::support::MockPrompter;
    use clic::{Outcome, ParseOptions, WarningKind};

    #[test]
    fn gh_default_subcommand_allow_cli_secret_and_prompting() {
        let Outcome::Run(def) =
            GhCli::parse_from(["--token", "ghp_ci_token"], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected Run");
        };
        assert_eq!(def.value.cmd, GhCommand::Status(Box::default()));
        assert_eq!(
            def.value
                .token
                .as_ref()
                .map(Secret::expose)
                .map(String::as_str),
            Some("ghp_ci_token")
        );

        let Outcome::Run(prompted) = GhCli::parse_with(
            ["pr", "create", "--draft"],
            Vec::<(&str, &str)>::new(),
            ParseOptions::new().with_prompter(MockPrompter::new([Some("Fix docs")])),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        let GhCommand::Pr {
            action: PrCmd::Create(pr),
        } = prompted.value.cmd
        else {
            panic!("expected Pr::Create");
        };
        assert_eq!(pr.title, "Fix docs");
        assert!(pr.body.is_empty());
        assert!(pr.draft);
    }

    #[test]
    fn gh_hidden_subcommand_hidden_and_deprecated_remaps_and_completions() {
        let Outcome::Run(dbg) =
            GhCli::parse_from(["debug-api", "/user"], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected Run");
        };
        assert_eq!(
            dbg.value.cmd,
            GhCommand::DebugApi {
                endpoint: "/user".into()
            }
        );

        let Outcome::Run(hidden_remap) = GhCli::parse_from(
            ["pr", "--pr-draft", "create", "-t", "Draft PR"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        let GhCommand::Pr {
            action: PrCmd::Create(draft_pr),
        } = hidden_remap.value.cmd
        else {
            panic!("expected Pr::Create");
        };
        assert_eq!(draft_pr.title, "Draft PR");
        assert!(draft_pr.draft);

        let Outcome::Run(negated_remap) = GhCli::parse_from(
            [
                "pr",
                "--pr-draft",
                "--no-pr-draft",
                "create",
                "-t",
                "Ready PR",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        let GhCommand::Pr {
            action: PrCmd::Create(ready_pr),
        } = negated_remap.value.cmd
        else {
            panic!("expected Pr::Create");
        };
        assert_eq!(ready_pr.title, "Ready PR");
        assert!(!ready_pr.draft);

        let Outcome::Run(dep_remap) = GhCli::parse_from(
            ["pr", "--max-prs", "10", "list"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(dep_remap.warnings.len(), 1);
        assert_eq!(dep_remap.warnings[0].kind(), WarningKind::Deprecated);

        let root_help = clic::render_help::<GhCli>();
        assert!(!root_help.contains("debug-api"), "{root_help}");
        let pr_help = clic::render_help_for::<GhCli>(&["pr"]);
        assert!(!pr_help.contains("--pr-draft"), "{pr_help}");

        #[cfg(feature = "completions")]
        for shell in ["bash", "zsh", "fish"] {
            let script = clic::render_completions::<GhCli>(shell).unwrap();
            assert!(!script.is_empty());
            assert!(!script.contains("debug-api"), "{shell}: {script}");
            assert!(!script.contains("pr-draft"), "{shell}: {script}");
        }
    }

    #[test]
    fn gh_api_issue_repo_run_and_external_extensions() {
        let Outcome::Run(api) = GhCli::parse_from(
            [
                "api",
                "-X",
                "POST",
                "-H",
                "Accept: application/vnd.github+json",
                "-f",
                "body=Ship it",
                "--paginate",
                "--slurp",
                "--jq",
                ".[].id",
                "repos/cli/cli/issues/1/comments",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        let GhCommand::Api(api_args) = api.value.cmd else {
            panic!("expected Api");
        };
        assert_eq!(api_args.method.as_deref(), Some("POST"));
        assert!(api_args.paginate && api_args.slurp);
        assert_eq!(api_args.jq.as_deref(), Some(".[].id"));
        assert_eq!(api_args.endpoint, "repos/cli/cli/issues/1/comments");

        let Outcome::Run(issue) = GhCli::parse_from(
            [
                "-R",
                "org/app",
                "issue",
                "ls",
                "-l",
                "bug",
                "-L",
                "50",
                "--json",
                "number,title",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(issue.value.target_repo.as_deref(), Some("org/app"));
        let GhCommand::Issue {
            action: IssueCmd::List(iss_args),
        } = issue.value.cmd
        else {
            panic!("expected Issue::List");
        };
        assert_eq!(iss_args.label, ["bug"]);
        assert_eq!(iss_args.limit, 50);
        assert_eq!(iss_args.query.json.as_deref(), Some("number,title"));

        let Outcome::Run(repo) = GhCli::parse_from(
            ["repo", "list", "--no-archived", "--visibility", "public"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        let GhCommand::Repo {
            action:
                RepoCmd::List {
                    archived,
                    visibility,
                    ..
                },
        } = repo.value.cmd
        else {
            panic!("expected Repo::List");
        };
        assert!(!archived);
        assert_eq!(visibility.as_deref(), Some("public"));

        let Outcome::Run(run) = GhCli::parse_from(
            ["run", "view", "98765", "--log-failed", "--exit-status"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        let GhCommand::Run {
            action:
                RunCmd::View {
                    run_id,
                    log_failed,
                    exit_status,
                    ..
                },
        } = run.value.cmd
        else {
            panic!("expected Run::View");
        };
        assert_eq!(run_id.as_deref(), Some("98765"));
        assert!(log_failed && exit_status);

        let Outcome::Run(ext) =
            GhCli::parse_from(["dash", "--config", "dash.yml"], Vec::<(&str, &str)>::new())
                .unwrap()
        else {
            panic!("expected Run");
        };
        assert_eq!(
            ext.value.cmd,
            GhCommand::External(vec![
                OsString::from("dash"),
                OsString::from("--config"),
                OsString::from("dash.yml"),
            ])
        );
    }
}
