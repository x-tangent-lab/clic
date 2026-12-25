//! Famous CLI example 16: GNU `find` 4.10.0.
//! Exercises `trigger` + `parse_args` recursive-descent expression parsing with
//! exact GNU operator precedence and lossless `OsString` preservation,
//! single-field newtype `#[derive(Clic)]` (`Glob`) with container `validate`,
//! `impl_value_from_str!` (`EntryType`), `impl_map_key_from_str!` (`PermClass`),
//! `delimiter = ','`, `min`/`max`, `conflicts_with`, `no_config`/`no_env`, and
//! direct `.validate()`.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;

use clic::Clic;

fn check_glob(glob: &Glob) -> Result<(), String> {
    let bytes = glob.0.as_encoded_bytes();
    if bytes.is_empty() {
        return Err("glob pattern must not be empty".to_owned());
    }
    if bytes.contains(&0) {
        return Err("glob pattern must not contain NUL".to_owned());
    }
    Ok(())
}

/// Validated glob pattern preserving raw `OsString` bytes.
#[derive(Debug, PartialEq, Eq, Clic)]
#[clic(validate = check_glob)]
pub struct Glob(pub OsString);

/// File entry type codes accepted by `-type` and `-xtype`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryType {
    Block,
    Char,
    Dir,
    Fifo,
    File,
    Link,
    Socket,
    Door,
}

impl FromStr for EntryType {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw {
            "b" | "block" => Ok(Self::Block),
            "c" | "char" => Ok(Self::Char),
            "d" | "dir" => Ok(Self::Dir),
            "p" | "fifo" | "pipe" => Ok(Self::Fifo),
            "f" | "file" => Ok(Self::File),
            "l" | "link" => Ok(Self::Link),
            "s" | "socket" => Ok(Self::Socket),
            "D" | "door" => Ok(Self::Door),
            other => Err(format!(
                "unknown entry type `{other}` (expected one of b, c, d, p, f, l, s, D)"
            )),
        }
    }
}

clic::impl_value_from_str!(EntryType, "entry-type");

/// Symbolic permission class keys accepted by `-perm`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PermClass {
    User,
    Group,
    Other,
    All,
}

impl FromStr for PermClass {
    type Err = String;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw {
            "u" | "user" => Ok(Self::User),
            "g" | "group" => Ok(Self::Group),
            "o" | "other" => Ok(Self::Other),
            "a" | "all" => Ok(Self::All),
            other => Err(format!("unknown permission class `{other}`")),
        }
    }
}

impl fmt::Display for PermClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::User => f.write_str("user"),
            Self::Group => f.write_str("group"),
            Self::Other => f.write_str("other"),
            Self::All => f.write_str("all"),
        }
    }
}

clic::impl_map_key_from_str!(PermClass, "perm-class");

/// Relative numeric predicate argument (`+N`, `-N`, or exact `N`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NumCmp {
    Exact(u64),
    Greater(u64),
    Less(u64),
}

/// Unit suffix for `-size N[bcwkMG]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SizeUnit {
    Blocks512,
    Bytes,
    Words2,
    KiB,
    MiB,
    GiB,
}

/// Parsed `-size` test operand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SizeSpec {
    pub cmp: NumCmp,
    pub unit: SizeUnit,
}

/// Match mode for `-perm [-/]MODE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermMatch {
    Exact,
    AllBits,
    AnyBit,
}

/// Parsed permission specification for `-perm`.
#[derive(Debug, PartialEq, Eq)]
pub enum PermMode {
    Octal(u32),
    Symbolic(BTreeMap<PermClass, String>),
}

#[derive(Debug, PartialEq, Eq)]
pub struct PermSpec {
    pub mode: PermMatch,
    pub value: PermMode,
}

/// Termination form of `-exec` / `-execdir`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecMode {
    PerFile,
    Batch,
}

/// Positional and normal expression options in GNU `find`.
#[derive(Debug, PartialEq, Eq)]
pub enum FindOption {
    Daystart,
    Follow,
    Nowarn,
    Regextype(String),
    Warn,
    Depth,
    Files0From(PathBuf),
    Maxdepth(u32),
    Mindepth(u32),
    Mount,
    Noleaf,
    Xdev,
    IgnoreReaddirRace,
    NoIgnoreReaddirRace,
}

/// All GNU `find` test predicates.
#[derive(Debug, PartialEq, Eq)]
pub enum FindTest {
    Amin(NumCmp),
    Anewer(PathBuf),
    Atime(NumCmp),
    Cmin(NumCmp),
    Cnewer(PathBuf),
    Context(String),
    Ctime(NumCmp),
    Empty,
    False,
    Fstype(String),
    Gid(NumCmp),
    Group(String),
    ILname(Glob),
    IName(Glob),
    Inum(NumCmp),
    IPath(Glob),
    IRegex(OsString),
    Links(NumCmp),
    Lname(Glob),
    Mmin(NumCmp),
    Mtime(NumCmp),
    Name(Glob),
    Newer(PathBuf),
    NewerXY {
        x: char,
        y: char,
        reference: OsString,
    },
    Nouser,
    Nogroup,
    Path(Glob),
    Perm(PermSpec),
    Readable,
    Writable,
    Executable,
    Regex(OsString),
    Samefile(PathBuf),
    Size(SizeSpec),
    True,
    Type(Vec<EntryType>),
    Uid(NumCmp),
    Used(NumCmp),
    User(String),
    XType(Vec<EntryType>),
}

/// All GNU `find` actions.
#[derive(Debug, PartialEq, Eq)]
pub enum FindAction {
    Delete,
    Print,
    Print0,
    Printf(String),
    Fprintf {
        file: PathBuf,
        format: String,
    },
    Fprint(PathBuf),
    Fprint0(PathBuf),
    Ls,
    Fls(PathBuf),
    Prune,
    Quit,
    Exec {
        command: Vec<OsString>,
        mode: ExecMode,
    },
    Execdir {
        command: Vec<OsString>,
        mode: ExecMode,
    },
    Ok {
        command: Vec<OsString>,
    },
    Okdir {
        command: Vec<OsString>,
    },
}

/// Parsed GNU `find` boolean expression AST.
#[derive(Debug, PartialEq, Eq)]
pub enum FindExpr {
    And(Box<FindExpr>, Box<FindExpr>),
    Or(Box<FindExpr>, Box<FindExpr>),
    Comma(Box<FindExpr>, Box<FindExpr>),
    Not(Box<FindExpr>),
    Option(FindOption),
    Test(FindTest),
    Action(FindAction),
}

fn is_find_expr_start(tok: &OsStr) -> bool {
    let bytes = tok.as_encoded_bytes();
    bytes == b"("
        || bytes == b"!"
        || (bytes.starts_with(b"-") && bytes.len() > 1 && !bytes.starts_with(b"--"))
}

fn parse_num_cmp(raw: &str, pred: &str) -> Result<NumCmp, String> {
    let (ctor, rest): (fn(u64) -> NumCmp, &str) = if let Some(r) = raw.strip_prefix('+') {
        (NumCmp::Greater, r)
    } else if let Some(r) = raw.strip_prefix('-') {
        (NumCmp::Less, r)
    } else {
        (NumCmp::Exact, raw)
    };
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("invalid numeric argument `{raw}` for `{pred}`"));
    }
    let val: u64 = rest
        .parse()
        .map_err(|_| format!("numeric argument `{raw}` for `{pred}` overflows u64"))?;
    Ok(ctor(val))
}

fn parse_size_spec(raw: &str) -> Result<SizeSpec, String> {
    let (num_part, unit) = match raw.chars().last() {
        Some('b') => (&raw[..raw.len() - 1], SizeUnit::Blocks512),
        Some('c') => (&raw[..raw.len() - 1], SizeUnit::Bytes),
        Some('w') => (&raw[..raw.len() - 1], SizeUnit::Words2),
        Some('k') => (&raw[..raw.len() - 1], SizeUnit::KiB),
        Some('M') => (&raw[..raw.len() - 1], SizeUnit::MiB),
        Some('G') => (&raw[..raw.len() - 1], SizeUnit::GiB),
        _ => (raw, SizeUnit::Blocks512),
    };
    let cmp = parse_num_cmp(num_part, "-size")?;
    Ok(SizeSpec { cmp, unit })
}

fn parse_entry_types(raw: &str, pred: &str) -> Result<Vec<EntryType>, String> {
    if raw.is_empty() {
        return Err(format!("missing type code for `{pred}`"));
    }
    raw.split(',').map(EntryType::from_str).collect()
}

fn parse_perm_spec(raw: &str) -> Result<PermSpec, String> {
    let (mode, body) = if let Some(rest) = raw.strip_prefix('-') {
        (PermMatch::AllBits, rest)
    } else if let Some(rest) = raw.strip_prefix('/') {
        (PermMatch::AnyBit, rest)
    } else {
        (PermMatch::Exact, raw)
    };
    if body.is_empty() {
        return Err(format!("invalid permission mode `{raw}`"));
    }
    if body.bytes().all(|b| matches!(b, b'0'..=b'7')) {
        let bits = u32::from_str_radix(body, 8)
            .map_err(|_| format!("octal permission `{raw}` overflows u32"))?;
        if bits > 0o7777 {
            return Err(format!("octal permission `{raw}` exceeds 07777"));
        }
        return Ok(PermSpec {
            mode,
            value: PermMode::Octal(bits),
        });
    }
    let mut map = BTreeMap::new();
    for clause in body.split(',') {
        let Some(op_pos) = clause.find(['=', '+', '-']) else {
            return Err(format!("invalid symbolic permission clause `{clause}`"));
        };
        let (who, op_and_perms) = clause.split_at(op_pos);
        if op_and_perms.len() == 1 && !op_and_perms.starts_with('=') {
            return Err(format!("missing permission bits in `{clause}`"));
        }
        if !op_and_perms[1..].bytes().all(|b| {
            matches!(
                b,
                b'r' | b'w' | b'x' | b'X' | b's' | b't' | b'u' | b'g' | b'o'
            )
        }) {
            return Err(format!("invalid symbolic permission bits in `{clause}`"));
        }
        if who.is_empty() {
            map.entry(PermClass::All)
                .and_modify(|v: &mut String| v.push_str(op_and_perms))
                .or_insert_with(|| op_and_perms.to_owned());
        } else {
            for ch in who.chars() {
                let mut buf = [0u8; 4];
                let class = PermClass::from_str(ch.encode_utf8(&mut buf))?;
                map.entry(class)
                    .and_modify(|v: &mut String| v.push_str(op_and_perms))
                    .or_insert_with(|| op_and_perms.to_owned());
            }
        }
    }
    Ok(PermSpec {
        mode,
        value: PermMode::Symbolic(map),
    })
}

struct ExprParser<'a> {
    tokens: &'a [OsString],
    pos: usize,
}

impl<'a> ExprParser<'a> {
    fn peek(&self) -> Option<&'a OsStr> {
        self.tokens.get(self.pos).map(OsString::as_os_str)
    }

    fn peek_str(&self) -> Option<&'a str> {
        self.peek().and_then(OsStr::to_str)
    }

    fn next_os(&mut self, pred: &str) -> Result<OsString, String> {
        let tok = self
            .tokens
            .get(self.pos)
            .ok_or_else(|| format!("missing argument to `{pred}`"))?;
        self.pos += 1;
        Ok(tok.clone())
    }

    fn next_str(&mut self, pred: &str) -> Result<&'a str, String> {
        let tok = self
            .tokens
            .get(self.pos)
            .ok_or_else(|| format!("missing argument to `{pred}`"))?;
        self.pos += 1;
        tok.to_str()
            .ok_or_else(|| format!("argument to `{pred}` must be valid UTF-8"))
    }

    fn next_glob(&mut self, pred: &str) -> Result<Glob, String> {
        let glob = Glob(self.next_os(pred)?);
        check_glob(&glob)?;
        Ok(glob)
    }

    fn parse_comma(&mut self) -> Result<FindExpr, String> {
        let mut lhs = self.parse_or()?;
        while self.peek_str() == Some(",") {
            self.pos += 1;
            let rhs = self.parse_or()?;
            lhs = FindExpr::Comma(Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_or(&mut self) -> Result<FindExpr, String> {
        let mut lhs = self.parse_and()?;
        while matches!(self.peek_str(), Some("-o" | "-or")) {
            self.pos += 1;
            let rhs = self.parse_and()?;
            lhs = FindExpr::Or(Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_and(&mut self) -> Result<FindExpr, String> {
        let mut lhs = self.parse_not()?;
        loop {
            match self.peek_str() {
                None | Some(")" | "," | "-o" | "-or") => break,
                Some("-a" | "-and") => {
                    self.pos += 1;
                    let rhs = self.parse_not()?;
                    lhs = FindExpr::And(Box::new(lhs), Box::new(rhs));
                }
                _ => {
                    let rhs = self.parse_not()?;
                    lhs = FindExpr::And(Box::new(lhs), Box::new(rhs));
                }
            }
        }
        Ok(lhs)
    }

    fn parse_not(&mut self) -> Result<FindExpr, String> {
        if matches!(self.peek_str(), Some("!" | "-not")) {
            self.pos += 1;
            let inner = self.parse_not()?;
            return Ok(FindExpr::Not(Box::new(inner)));
        }
        self.parse_primary()
    }

    fn parse_exec_cmd(
        &mut self,
        pred: &str,
        allow_plus: bool,
    ) -> Result<(Vec<OsString>, ExecMode), String> {
        let mut cmd = Vec::new();
        while let Some(tok) = self.peek() {
            self.pos += 1;
            if tok == OsStr::new(";") {
                if cmd.is_empty() {
                    return Err(format!("missing command for `{pred}`"));
                }
                return Ok((cmd, ExecMode::PerFile));
            }
            if allow_plus
                && tok == OsStr::new("+")
                && cmd.last().is_some_and(|prev| prev == OsStr::new("{}"))
            {
                if cmd.len() < 2 {
                    return Err(format!("missing command before `{{}} +` for `{pred}`"));
                }
                return Ok((cmd, ExecMode::Batch));
            }
            cmd.push(tok.to_os_string());
        }
        if allow_plus {
            Err(format!("missing `;` or `+` terminator for `{pred}`"))
        } else {
            Err(format!("missing `;` terminator for `{pred}`"))
        }
    }

    fn parse_primary(&mut self) -> Result<FindExpr, String> {
        let Some(tok) = self.peek() else {
            return Err("unexpected end of find expression".to_owned());
        };
        let Some(pred) = tok.to_str() else {
            return Err(format!("unexpected non-UTF-8 predicate `{tok:?}`"));
        };
        self.pos += 1;
        match pred {
            "(" => {
                if self.peek_str() == Some(")") {
                    return Err("empty parentheses `()` in find expression".to_owned());
                }
                let inner = self.parse_comma()?;
                if self.peek_str() != Some(")") {
                    return Err("missing closing `)` in find expression".to_owned());
                }
                self.pos += 1;
                Ok(inner)
            }
            ")" => Err("unexpected `)` in find expression".to_owned()),
            "," | "-o" | "-or" | "-a" | "-and" => {
                Err(format!("unexpected operator `{pred}` in find expression"))
            }

            // Positional options
            "-daystart" => Ok(FindExpr::Option(FindOption::Daystart)),
            "-follow" => Ok(FindExpr::Option(FindOption::Follow)),
            "-nowarn" => Ok(FindExpr::Option(FindOption::Nowarn)),
            "-regextype" => Ok(FindExpr::Option(FindOption::Regextype(
                self.next_str(pred)?.to_owned(),
            ))),
            "-warn" => Ok(FindExpr::Option(FindOption::Warn)),

            // Normal options
            "-d" | "-depth" => Ok(FindExpr::Option(FindOption::Depth)),
            "-files0-from" => Ok(FindExpr::Option(FindOption::Files0From(PathBuf::from(
                self.next_os(pred)?,
            )))),
            "-maxdepth" => {
                let raw = self.next_str(pred)?;
                let depth: u32 = raw
                    .parse()
                    .map_err(|_| format!("invalid depth `{raw}` for `-maxdepth`"))?;
                Ok(FindExpr::Option(FindOption::Maxdepth(depth)))
            }
            "-mindepth" => {
                let raw = self.next_str(pred)?;
                let depth: u32 = raw
                    .parse()
                    .map_err(|_| format!("invalid depth `{raw}` for `-mindepth`"))?;
                Ok(FindExpr::Option(FindOption::Mindepth(depth)))
            }
            "-mount" => Ok(FindExpr::Option(FindOption::Mount)),
            "-noleaf" => Ok(FindExpr::Option(FindOption::Noleaf)),
            "-xdev" => Ok(FindExpr::Option(FindOption::Xdev)),
            "-ignore_readdir_race" => Ok(FindExpr::Option(FindOption::IgnoreReaddirRace)),
            "-noignore_readdir_race" => Ok(FindExpr::Option(FindOption::NoIgnoreReaddirRace)),

            // Tests
            "-amin" => Ok(FindExpr::Test(FindTest::Amin(parse_num_cmp(
                self.next_str(pred)?,
                pred,
            )?))),
            "-anewer" => Ok(FindExpr::Test(FindTest::Anewer(PathBuf::from(
                self.next_os(pred)?,
            )))),
            "-atime" => Ok(FindExpr::Test(FindTest::Atime(parse_num_cmp(
                self.next_str(pred)?,
                pred,
            )?))),
            "-cmin" => Ok(FindExpr::Test(FindTest::Cmin(parse_num_cmp(
                self.next_str(pred)?,
                pred,
            )?))),
            "-cnewer" => Ok(FindExpr::Test(FindTest::Cnewer(PathBuf::from(
                self.next_os(pred)?,
            )))),
            "-context" => Ok(FindExpr::Test(FindTest::Context(
                self.next_str(pred)?.to_owned(),
            ))),
            "-ctime" => Ok(FindExpr::Test(FindTest::Ctime(parse_num_cmp(
                self.next_str(pred)?,
                pred,
            )?))),
            "-empty" => Ok(FindExpr::Test(FindTest::Empty)),
            "-false" => Ok(FindExpr::Test(FindTest::False)),
            "-fstype" => Ok(FindExpr::Test(FindTest::Fstype(
                self.next_str(pred)?.to_owned(),
            ))),
            "-gid" => Ok(FindExpr::Test(FindTest::Gid(parse_num_cmp(
                self.next_str(pred)?,
                pred,
            )?))),
            "-group" => Ok(FindExpr::Test(FindTest::Group(
                self.next_str(pred)?.to_owned(),
            ))),
            "-ilname" => Ok(FindExpr::Test(FindTest::ILname(self.next_glob(pred)?))),
            "-iname" => Ok(FindExpr::Test(FindTest::IName(self.next_glob(pred)?))),
            "-inum" => Ok(FindExpr::Test(FindTest::Inum(parse_num_cmp(
                self.next_str(pred)?,
                pred,
            )?))),
            "-ipath" | "-iwholename" => Ok(FindExpr::Test(FindTest::IPath(self.next_glob(pred)?))),
            "-iregex" => Ok(FindExpr::Test(FindTest::IRegex(self.next_os(pred)?))),
            "-links" => Ok(FindExpr::Test(FindTest::Links(parse_num_cmp(
                self.next_str(pred)?,
                pred,
            )?))),
            "-lname" => Ok(FindExpr::Test(FindTest::Lname(self.next_glob(pred)?))),
            "-mmin" => Ok(FindExpr::Test(FindTest::Mmin(parse_num_cmp(
                self.next_str(pred)?,
                pred,
            )?))),
            "-mtime" => Ok(FindExpr::Test(FindTest::Mtime(parse_num_cmp(
                self.next_str(pred)?,
                pred,
            )?))),
            "-name" => Ok(FindExpr::Test(FindTest::Name(self.next_glob(pred)?))),
            "-newer" => Ok(FindExpr::Test(FindTest::Newer(PathBuf::from(
                self.next_os(pred)?,
            )))),
            "-nouser" => Ok(FindExpr::Test(FindTest::Nouser)),
            "-nogroup" => Ok(FindExpr::Test(FindTest::Nogroup)),
            "-path" | "-wholename" => Ok(FindExpr::Test(FindTest::Path(self.next_glob(pred)?))),
            "-perm" => Ok(FindExpr::Test(FindTest::Perm(parse_perm_spec(
                self.next_str(pred)?,
            )?))),
            "-readable" => Ok(FindExpr::Test(FindTest::Readable)),
            "-writable" => Ok(FindExpr::Test(FindTest::Writable)),
            "-executable" => Ok(FindExpr::Test(FindTest::Executable)),
            "-regex" => Ok(FindExpr::Test(FindTest::Regex(self.next_os(pred)?))),
            "-samefile" => Ok(FindExpr::Test(FindTest::Samefile(PathBuf::from(
                self.next_os(pred)?,
            )))),
            "-size" => Ok(FindExpr::Test(FindTest::Size(parse_size_spec(
                self.next_str(pred)?,
            )?))),
            "-true" => Ok(FindExpr::Test(FindTest::True)),
            "-type" => Ok(FindExpr::Test(FindTest::Type(parse_entry_types(
                self.next_str(pred)?,
                pred,
            )?))),
            "-uid" => Ok(FindExpr::Test(FindTest::Uid(parse_num_cmp(
                self.next_str(pred)?,
                pred,
            )?))),
            "-used" => Ok(FindExpr::Test(FindTest::Used(parse_num_cmp(
                self.next_str(pred)?,
                pred,
            )?))),
            "-user" => Ok(FindExpr::Test(FindTest::User(
                self.next_str(pred)?.to_owned(),
            ))),
            "-xtype" => Ok(FindExpr::Test(FindTest::XType(parse_entry_types(
                self.next_str(pred)?,
                pred,
            )?))),

            // Actions
            "-delete" => Ok(FindExpr::Action(FindAction::Delete)),
            "-print" => Ok(FindExpr::Action(FindAction::Print)),
            "-print0" => Ok(FindExpr::Action(FindAction::Print0)),
            "-printf" => Ok(FindExpr::Action(FindAction::Printf(
                self.next_str(pred)?.to_owned(),
            ))),
            "-fprintf" => {
                let file = PathBuf::from(self.next_os(pred)?);
                let format = self.next_str(pred)?.to_owned();
                Ok(FindExpr::Action(FindAction::Fprintf { file, format }))
            }
            "-fprint" => Ok(FindExpr::Action(FindAction::Fprint(PathBuf::from(
                self.next_os(pred)?,
            )))),
            "-fprint0" => Ok(FindExpr::Action(FindAction::Fprint0(PathBuf::from(
                self.next_os(pred)?,
            )))),
            "-ls" => Ok(FindExpr::Action(FindAction::Ls)),
            "-fls" => Ok(FindExpr::Action(FindAction::Fls(PathBuf::from(
                self.next_os(pred)?,
            )))),
            "-prune" => Ok(FindExpr::Action(FindAction::Prune)),
            "-quit" => Ok(FindExpr::Action(FindAction::Quit)),
            "-exec" => {
                let (command, mode) = self.parse_exec_cmd(pred, true)?;
                Ok(FindExpr::Action(FindAction::Exec { command, mode }))
            }
            "-execdir" => {
                let (command, mode) = self.parse_exec_cmd(pred, true)?;
                Ok(FindExpr::Action(FindAction::Execdir { command, mode }))
            }
            "-ok" => {
                let (command, _) = self.parse_exec_cmd(pred, false)?;
                Ok(FindExpr::Action(FindAction::Ok { command }))
            }
            "-okdir" => {
                let (command, _) = self.parse_exec_cmd(pred, false)?;
                Ok(FindExpr::Action(FindAction::Okdir { command }))
            }

            other => {
                if let Some(xy) = other.strip_prefix("-newer") {
                    let mut chars = xy.chars();
                    if let (Some(x), Some(y), None) = (chars.next(), chars.next(), chars.next()) {
                        let valid_x = matches!(x, 'a' | 'B' | 'c' | 'm');
                        let valid_y = matches!(y, 'a' | 'B' | 'c' | 'm' | 't');
                        if !valid_x || !valid_y {
                            return Err(format!("invalid timestamp specifier `{other}`"));
                        }
                        let reference = self.next_os(other)?;
                        return Ok(FindExpr::Test(FindTest::NewerXY { x, y, reference }));
                    }
                }
                Err(format!("unknown find predicate `{other}`"))
            }
        }
    }
}

/// Parses a GNU `find` expression token sequence into a precedence-preserving AST.
pub fn parse_find_expr(args: &[OsString]) -> Result<FindExpr, String> {
    if args.is_empty() {
        return Err("find expression must not be empty".to_owned());
    }
    let mut parser = ExprParser {
        tokens: args,
        pos: 0,
    };
    let expr = parser.parse_comma()?;
    if let Some(extra) = parser.peek() {
        return Err(format!(
            "unexpected trailing token `{}` in find expression",
            extra.to_string_lossy()
        ));
    }
    Ok(expr)
}

fn validate_find_expr(expr: &FindExpr) -> Result<(), String> {
    match expr {
        FindExpr::And(a, b) | FindExpr::Or(a, b) | FindExpr::Comma(a, b) => {
            validate_find_expr(a)?;
            validate_find_expr(b)
        }
        FindExpr::Not(inner) => validate_find_expr(inner),
        FindExpr::Test(
            FindTest::Name(g)
            | FindTest::IName(g)
            | FindTest::Path(g)
            | FindTest::IPath(g)
            | FindTest::Lname(g)
            | FindTest::ILname(g),
        ) => check_glob(g),
        FindExpr::Option(_) | FindExpr::Test(_) | FindExpr::Action(_) => Ok(()),
    }
}

fn validate_opt_find_expr(expr: &Option<FindExpr>) -> Result<(), String> {
    if let Some(ast) = expr {
        validate_find_expr(ast)?;
    }
    Ok(())
}

/// File hierarchy search CLI modeled after GNU `find` 4.10.0.
#[derive(Debug, PartialEq, Clic)]
#[clic(name = "find", version = "4.10.0", no_config, no_env)]
pub struct FindCli {
    /// Follow symbolic links only while processing command-line arguments
    #[clic(
        short = 'H',
        conflicts_with = "follow_all",
        conflicts_with = "no_follow"
    )]
    pub follow_cmdline: bool,
    /// Follow all symbolic links
    #[clic(short = 'L', conflicts_with = "no_follow")]
    pub follow_all: bool,
    /// Never follow symbolic links (default)
    #[clic(short = 'P')]
    pub no_follow: bool,
    /// Query optimization level (0..=3)
    #[clic(short = 'O', min = 0, max = 3)]
    pub optimization: Option<u8>,
    /// Comma-separated diagnostic debug options
    #[clic(short = 'D', delimiter = ',', default)]
    pub debug: Vec<String>,
    /// Starting-point directories or files
    #[clic(positional, default, value_hint = "dir")]
    pub paths: Vec<clic::Path>,
    /// Find predicate/action expression AST
    #[clic(
        positional,
        trailing,
        trigger = is_find_expr_start,
        parse_args = parse_find_expr,
        validate = validate_opt_find_expr,
        default
    )]
    pub expr: Option<FindExpr>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clic::{ErrorKind, Outcome};

    #[test]
    fn find_root_options_paths_and_nested_precedence_ast() {
        let Outcome::Run(parsed) = FindCli::parse_from(
            [
                "-H",
                "-O3",
                "-D",
                "opt,tree",
                "src",
                "tests",
                "!",
                "-name",
                "*.tmp",
                "-type",
                "f,l",
                "-o",
                "(",
                "-maxdepth",
                "2",
                "-size",
                "+10k",
                "-perm",
                "-u=rw,o=r",
                "-delete",
                ")",
                ",",
                "-print0",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        let v = parsed.value;
        assert!(v.follow_cmdline && !v.follow_all && !v.no_follow);
        assert_eq!(v.optimization, Some(3));
        assert_eq!(v.debug, ["opt", "tree"]);
        assert_eq!(v.paths.len(), 2);

        let expected = FindExpr::Comma(
            Box::new(FindExpr::Or(
                Box::new(FindExpr::And(
                    Box::new(FindExpr::Not(Box::new(FindExpr::Test(FindTest::Name(
                        Glob(OsString::from("*.tmp")),
                    ))))),
                    Box::new(FindExpr::Test(FindTest::Type(vec![
                        EntryType::File,
                        EntryType::Link,
                    ]))),
                )),
                Box::new(FindExpr::And(
                    Box::new(FindExpr::And(
                        Box::new(FindExpr::And(
                            Box::new(FindExpr::Option(FindOption::Maxdepth(2))),
                            Box::new(FindExpr::Test(FindTest::Size(SizeSpec {
                                cmp: NumCmp::Greater(10),
                                unit: SizeUnit::KiB,
                            }))),
                        )),
                        Box::new(FindExpr::Test(FindTest::Perm(PermSpec {
                            mode: PermMatch::AllBits,
                            value: PermMode::Symbolic(BTreeMap::from([
                                (PermClass::User, "=rw".to_owned()),
                                (PermClass::Other, "=r".to_owned()),
                            ])),
                        }))),
                    )),
                    Box::new(FindExpr::Action(FindAction::Delete)),
                )),
            )),
            Box::new(FindExpr::Action(FindAction::Print0)),
        );
        assert_eq!(v.expr, Some(expected));

        let Outcome::Run(simple) = FindCli::parse_from(
            ["-H", "-O3", "src", "tests", "-name", "*.rs", "-delete"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(simple.value.paths.len(), 2);
        assert_eq!(
            simple.value.expr,
            Some(FindExpr::And(
                Box::new(FindExpr::Test(FindTest::Name(Glob(OsString::from("*.rs"))))),
                Box::new(FindExpr::Action(FindAction::Delete)),
            ))
        );
    }

    #[test]
    fn find_exec_batch_per_file_fprintf_newerxy_and_all_predicate_families() {
        let Outcome::Run(parsed) = FindCli::parse_from(
            [
                ".",
                "-daystart",
                "-regextype",
                "posix-extended",
                "-mindepth",
                "1",
                "-xdev",
                "-ignore_readdir_race",
                "-newerBt",
                "2025-01-01",
                "-perm",
                "/0111",
                "-mtime",
                "-7",
                "-readable",
                "-fprintf",
                "report.txt",
                "%p %s\\n",
                "-exec",
                "grep",
                "--color=never",
                "TODO",
                "{}",
                "+",
                "-execdir",
                "chmod",
                "644",
                "{}",
                ";",
                "-ok",
                "rm",
                "{}",
                ";",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        let expr = parsed.value.expr.expect("expression parsed");
        let rendered = format!("{expr:?}");
        assert!(rendered.contains("Daystart"), "{rendered}");
        assert!(rendered.contains("posix-extended"), "{rendered}");
        assert!(rendered.contains("Mindepth(1)"), "{rendered}");
        assert!(rendered.contains("Xdev"), "{rendered}");
        assert!(rendered.contains("IgnoreReaddirRace"), "{rendered}");
        assert!(
            rendered.contains("NewerXY { x: 'B', y: 't', reference: \"2025-01-01\" }"),
            "{rendered}"
        );
        assert!(rendered.contains("Octal(73)"), "{rendered}");
        assert!(rendered.contains("Mtime(Less(7))"), "{rendered}");
        assert!(rendered.contains("Readable"), "{rendered}");
        assert!(
            rendered.contains("Fprintf { file: \"report.txt\", format: \"%p %s\\\\n\" }"),
            "{rendered}"
        );
        assert!(rendered.contains("mode: Batch"), "{rendered}");
        assert!(rendered.contains("mode: PerFile"), "{rendered}");
        assert!(
            rendered.contains("Ok { command: [\"rm\", \"{}\"] }"),
            "{rendered}"
        );

        // `--` disables trigger so literal `(` and `-name` flow into `paths`.
        let Outcome::Run(escaped) =
            FindCli::parse_from(["--", "(", "-name"], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected Run");
        };
        assert_eq!(escaped.value.paths.len(), 2);
        assert_eq!(escaped.value.expr, None);
    }

    #[cfg(unix)]
    #[test]
    fn find_preserves_non_utf8_osstring_in_name_and_exec() {
        use std::os::unix::ffi::OsStrExt;

        let raw_pat = OsStr::from_bytes(b"*.raw-\xff").to_os_string();
        let raw_arg = OsStr::from_bytes(b"arg-\xfe").to_os_string();
        let Outcome::Run(parsed) = FindCli::parse_from(
            vec![
                OsString::from("."),
                OsString::from("-name"),
                raw_pat.clone(),
                OsString::from("-exec"),
                OsString::from("echo"),
                raw_arg.clone(),
                OsString::from("{}"),
                OsString::from(";"),
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(
            parsed.value.expr,
            Some(FindExpr::And(
                Box::new(FindExpr::Test(FindTest::Name(Glob(raw_pat)))),
                Box::new(FindExpr::Action(FindAction::Exec {
                    command: vec![OsString::from("echo"), raw_arg, OsString::from("{}")],
                    mode: ExecMode::PerFile,
                })),
            ))
        );
    }

    #[test]
    fn find_rejects_malformed_expressions_and_validates_direct_structs() {
        for bad in [
            vec!["(", "-name", "*.rs"],
            vec!["(", ")"],
            vec!["-name", "*.rs", ")"],
            vec!["-o", "-print"],
            vec!["-name", "*.rs", "-o"],
            vec!["-exec", "echo", "{}"],
            vec!["-exec", ";"],
            vec!["-ok", "rm", "{}", "+"],
            vec!["-newertm", "ref"],
            vec!["-type", "z"],
            vec!["-name", ""],
            vec!["-unknown-pred"],
        ] {
            let err = FindCli::parse_from(&bad, Vec::<(&str, &str)>::new()).unwrap_err();
            assert_eq!(err.kind(), ErrorKind::Deserialize, "args {bad:?}: {err}");
        }

        let bad = FindCli {
            follow_cmdline: true,
            follow_all: true,
            no_follow: false,
            optimization: Some(4),
            debug: Vec::new(),
            paths: Vec::new(),
            expr: Some(FindExpr::Test(FindTest::Name(Glob(OsString::new())))),
        };
        let err = bad.validate().unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Validation);
        assert_eq!(err.issues().len(), 3, "{err}");

        // Verify `impl_value_from_str!` and `impl_map_key_from_str!` work via `Clic`.
        #[derive(Debug, PartialEq, Clic)]
        #[clic(name = "find-types", no_config, no_env)]
        struct TypeProbe {
            kind: EntryType,
            #[clic(default)]
            perms: BTreeMap<PermClass, String>,
        }
        let Outcome::Run(probe) = TypeProbe::parse_from(
            ["--kind", "d", "--perms.user=rwx", "--perms.other=r"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(probe.value.kind, EntryType::Dir);
        assert_eq!(probe.value.perms[&PermClass::User], "rwx");
        assert_eq!(probe.value.perms[&PermClass::Other], "r");
    }
}
