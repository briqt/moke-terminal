// Copyright (C) 2026 郑州墨客智能科技有限公司
// SPDX-License-Identifier: GPL-3.0-or-later

//! The given files put in reading order, with every `Include` replaced by what it names.

use super::parse::{Keyword, Line, any_of, glob, line};
use super::{SshConfigContext, SshConfigError, SshConfigFile, SshConfigSkipped};
use std::collections::HashSet;

/// Far more than any real configuration, and little enough to read on a phone.
const MAX_BYTES: usize = 1 << 20;
/// Files that include one another can multiply.
const MAX_STEPS: usize = 200_000;
/// ssh gives up at the same depth.
const MAX_DEPTH: usize = 16;

pub(super) enum Op {
    /// The next file of its own right: what was active before does not matter to it.
    File,
    /// An included file starts and ends. It sees the state it was included in, and leaves it alone.
    Enter,
    Leave,
    Host(Vec<String>),
    Match(Vec<Test>),
    Set(Keyword, String),
    Paths(Keyword, Vec<String>),
    Bad(Keyword),
    Unknown(String),
}

/// One condition of a `Match` line.
pub(super) struct Test {
    pub negated: bool,
    pub subject: Subject,
    /// Empty for those that take none.
    pub patterns: String,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Subject {
    All,
    Final,
    /// True in the same reading as `Final`, but does not ask for it.
    Canonical,
    Host,
    OriginalHost,
    User,
    LocalUser,
    Tagged,
    Command,
    SessionType,
    /// Not answered here, by the name to give as the reason. `Match exec` would run a command.
    Unanswered(String),
    /// The line could not be read.
    Broken,
}

pub(super) struct Step {
    pub op: Op,
    pub file: usize,
    pub line: u32,
    /// For a block that does not apply: the step after it.
    pub after: usize,
}

pub(super) struct Program {
    pub directory: bool,
    pub steps: Vec<Step>,
    /// `Match final` makes ssh read everything a second time. `Match !final` does not, though
    /// it did in older versions.
    pub twice: bool,
    /// Arguments of `Include` that lead too deep, by where they stand.
    pub cut: HashSet<(usize, u32, String)>,
}

pub(super) struct Sources<'a> {
    pub files: Vec<&'a SshConfigFile>,
    /// Files before this one are the user's, the others belong to the system.
    users: usize,
    lines: Vec<Vec<(u32, Line)>>,
    context: &'a SshConfigContext,
    system_dir: Option<&'a str>,
    matches: Option<&'a SshConfigMatches>,
}

/// The ordered files selected by a desktop reader. Indices are local to
/// the respective user or system slice. An empty list is a verified absence;
/// an absent pattern is unresolved and cannot authorize a direct route.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SshConfigMatches {
    pub user: std::collections::BTreeMap<String, Vec<usize>>,
    pub system: std::collections::BTreeMap<String, Vec<usize>>,
}

impl SshConfigMatches {
    fn lookup(&self, system: bool, pattern: &str) -> Option<&[usize]> {
        let matches = if system { &self.system } else { &self.user };
        matches.get(pattern).map(Vec::as_slice)
    }
}

/// Desktop roots use absolute paths. Keep Unix backslashes and case intact.
pub fn ssh_config_path(path: &str, root: &str) -> String {
    if root.starts_with('/') {
        path.to_owned()
    } else {
        path.replace('\\', "/")
    }
}

fn component(pattern: &str, name: &str) -> bool {
    glob(pattern, name) && (!name.starts_with('.') || pattern.starts_with('.'))
}

/// A pattern of `Include` against the name of a file. A name without a folder, all that a file
/// picker tells, is compared with the last part.
fn names_file(pattern: &str, name: &str) -> bool {
    if !name.contains('/') {
        let last = pattern.rsplit('/').next().unwrap_or_default();
        return !name.is_empty() && component(last, name);
    }
    let (pattern, name) = (pattern.split('/'), name.split('/'));
    pattern.clone().count() == name.clone().count()
        && pattern.zip(name).all(|(p, n)| component(p, n))
}

/// Which paths a desktop reader may look up for these Include directives.
/// Pass the system directory only when reading a system configuration.
/// Paths are patterns, not permission to open a file.
pub fn ssh_config_includes(bytes: &[u8], home: &str, system: Option<&str>) -> Vec<String> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return vec![];
    };
    text.trim_start_matches('\u{feff}')
        .lines()
        .filter_map(|s| {
            if let Some(Line::Include(patterns)) = line(s) {
                Some(patterns)
            } else {
                None
            }
        })
        .flatten()
        .filter_map(|arg| include_pattern(&arg, home, system))
        .collect()
}

/// Match one path component with the same rules used for a supplied snapshot.
pub fn ssh_config_component(pattern: &str, name: &str) -> bool {
    component(&pattern.to_ascii_lowercase(), &name.to_ascii_lowercase())
}

fn include_pattern(pattern: &str, home: &str, system: Option<&str>) -> Option<String> {
    let root = system.unwrap_or(home);
    let home = ssh_config_path(home, root);
    let pattern = ssh_config_path(pattern, root);
    if pattern.starts_with("//")
        || pattern.contains("${")
        || pattern.contains('%')
        || (system.is_some() && pattern.starts_with('~'))
        || (pattern.starts_with('~') && !pattern.starts_with("~/"))
    {
        return None;
    }
    let pattern = if let Some(rest) = pattern.strip_prefix("~/") {
        format!("{home}/{rest}")
    } else if pattern.starts_with('/')
        || !root.starts_with('/') && pattern.as_bytes().get(1..3) == Some(b":/")
    {
        pattern
    } else if let Some(system) = system {
        format!(
            "{}/{pattern}",
            ssh_config_path(system, root).trim_end_matches('/')
        )
    } else {
        format!("{home}/.ssh/{pattern}")
    };
    Some(without_dots(&pattern))
}

// A single dot can be removed without knowing the target of a link.
fn without_dots(text: &str) -> String {
    text.split('/')
        .filter(|p| *p != ".")
        .collect::<Vec<_>>()
        .join("/")
}

impl<'a> Sources<'a> {
    pub fn read(
        files: &'a [SshConfigFile],
        context: &'a SshConfigContext,
    ) -> Result<Self, SshConfigError> {
        let users = files.len();
        let files: Vec<_> = files.iter().chain(&context.system).collect();
        if files.iter().map(|f| f.content.len()).sum::<usize>() > MAX_BYTES {
            return Err(SshConfigError::TooLarge);
        }
        let lines = files
            .iter()
            .map(|f| {
                let text = String::from_utf8_lossy(&f.content);
                let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
                (1..)
                    .zip(text.split('\n'))
                    .filter_map(|(n, raw)| Some((n, line(raw)?)))
                    .collect()
            })
            .collect();
        Ok(Self {
            files,
            users,
            lines,
            context,
            system_dir: None,
            matches: None,
        })
    }

    /// The files an argument of `Include` stands for. `chain` are those being read.
    fn find(&self, pattern: &str, chain: &[usize]) -> Vec<usize> {
        if let Some(root) = self.system_dir {
            let system = (chain[0] >= self.users).then_some(root);
            let Some(pattern) = include_pattern(pattern, &self.context.home, system) else {
                return Vec::new();
            };
            let key = |s: &str| {
                if root.starts_with('/') {
                    without_dots(s)
                } else {
                    without_dots(&ssh_config_path(s, root)).to_ascii_lowercase()
                }
            };
            let pattern = key(&pattern);
            let names = |n: usize| key(&self.files[n].name);
            let mut files: Vec<_> = (0..self.files.len())
                .filter(|i| {
                    if chain.contains(i) {
                        return false;
                    }
                    let name = names(*i);
                    name.contains('/') && names_file(&pattern, &name)
                })
                .collect();
            files.sort_by_cached_key(|i| names(*i));
            return files;
        }
        let home = self.context.home.as_str();
        let home = if home.is_empty() { "~" } else { home };
        let folder = if chain[0] < self.users {
            format!("{home}/.ssh")
        } else {
            "/etc/ssh".to_owned()
        };
        let pattern = pattern.replace("${HOME}", home).replace("%d", home);
        let pattern = if let Some(rest) = pattern.strip_prefix("~/") {
            format!("{home}/{rest}")
        } else if pattern.starts_with('/') || pattern.starts_with(&format!("{home}/")) {
            pattern
        } else {
            format!("{folder}/{pattern}")
        };
        let mut found: Vec<_> = (0..self.files.len())
            .filter(|i| !chain.contains(i) && names_file(&pattern, &self.files[*i].name))
            .collect();
        found.sort_by_key(|i| &self.files[*i].name);
        found
    }

    /// A successful scan with no matches is different from a pattern we
    /// could not examine. Neither a cycle nor an invalid index proves absence.
    fn selection(&self, arg: &str, chain: &[usize]) -> Option<Vec<usize>> {
        let Some(matches) = self.matches else {
            let files = self.find(arg, chain);
            return (!files.is_empty()).then_some(files);
        };
        let system = chain[0] >= self.users;
        let pattern = include_pattern(arg, &self.context.home, self.system_dir.filter(|_| system))?;
        let (base, end) = if system {
            (self.users, self.files.len())
        } else {
            (0, self.users)
        };
        matches
            .lookup(system, &pattern)?
            .iter()
            .map(|index| {
                let file = base.checked_add(*index)?;
                (file < end && !chain.contains(&file)).then_some(file)
            })
            .collect()
    }

    fn includes(&self, file: usize) -> impl Iterator<Item = &str> {
        let lines = self.lines[file].iter();
        lines
            .filter_map(|(_, line)| match line {
                Line::Include(args) => Some(args),
                _ => None,
            })
            .flatten()
            .map(String::as_str)
    }

    /// How many times the user's files name a file that is not here.
    pub fn missing(&self) -> u32 {
        (0..self.users)
            .flat_map(|file| self.includes(file).map(move |arg| (file, arg)))
            .filter(|(file, arg)| self.selection(arg, &[*file]).is_none())
            .count() as u32
    }

    /// Lines that are passed over, for each of the user's files.
    pub fn skipped(&self) -> Vec<SshConfigSkipped> {
        let ignored: Vec<_> = self
            .lines
            .iter()
            .flatten()
            .filter_map(|(_, line)| match line {
                Line::Set("IgnoreUnknown", patterns) => Some(patterns.to_ascii_lowercase()),
                _ => None,
            })
            .collect();
        let expected = |keyword: &str| {
            let keyword = keyword.to_ascii_lowercase();
            ignored.iter().any(|p| any_of(p.split(','), &keyword))
        };
        self.skipped_where(self.users, |_, _, keyword| !expected(keyword))
    }
    /// The same for a program with an explicit root, leaving out files it never reaches.
    pub fn skipped_in_directory(
        &self,
        program: &Program,
        unknown: &HashSet<(usize, u32)>,
    ) -> Vec<SshConfigSkipped> {
        let steps = program.steps.iter();
        let used: HashSet<_> = steps.map(|s| self.files[s.file].name.as_str()).collect();
        let mut skipped = self.skipped_where(self.files.len(), |file, line, _| {
            unknown.contains(&(file, line))
        });
        skipped.retain(|s| used.contains(s.file.as_str()));
        skipped
    }
    fn skipped_where(
        &self,
        count: usize,
        unknown: impl Fn(usize, u32, &str) -> bool,
    ) -> Vec<SshConfigSkipped> {
        (0..count)
            .map(|file| SshConfigSkipped {
                file: self.files[file].name.clone(),
                lines: self.lines[file]
                    .iter()
                    .filter(|(at, line)| match line {
                        Line::Bad(..) => true,
                        Line::Unknown(keyword) => unknown(file, *at, keyword),
                        Line::Match(args) => {
                            tests(args).iter().any(|t| t.subject == Subject::Broken)
                        }
                        _ => false,
                    })
                    .map(|(n, _)| *n)
                    .collect(),
            })
            .filter(|s| !s.lines.is_empty())
            .collect()
    }

    /// Each file that no other includes is a configuration of its own.
    fn roots(&self, files: std::ops::Range<usize>) -> Vec<usize> {
        let mut roots = Vec::new();
        let mut reached = HashSet::new();
        let included: HashSet<_> = files
            .clone()
            .flat_map(|file| {
                self.includes(file)
                    .flat_map(move |arg| self.find(arg, &[file]))
            })
            .collect();
        // Files that include one another in a circle start at the first of them.
        let first = files.clone().filter(|f| !included.contains(f));
        for root in first.chain(files.clone()) {
            if reached.contains(&root) {
                continue;
            }
            roots.push(root);
            let mut left = vec![root];
            while let Some(file) = left.pop() {
                if reached.insert(file) {
                    left.extend(self.includes(file).flat_map(|arg| self.find(arg, &[file])));
                }
            }
        }
        roots
    }

    pub fn programs(&self) -> Result<Vec<Program>, SshConfigError> {
        let system = self.roots(self.users..self.files.len());
        self.roots(0..self.users)
            .into_iter()
            .map(|root| self.program(std::iter::once(root).chain(system.iter().copied())))
            .collect()
    }

    /// Unlike an import, each supplied source has an explicit root. Extra
    /// files can only be reached by Include, even if the user file is absent.
    pub fn directory(
        &mut self,
        system: &'a str,
        matches: Option<&'a SshConfigMatches>,
    ) -> Result<Program, SshConfigError> {
        self.system_dir = Some(system);
        self.matches = matches;
        let user = (self.users > 0).then_some(0);
        let system = (self.users < self.files.len()).then_some(self.users);
        self.program(user.into_iter().chain(system))
    }

    fn program(&self, roots: impl Iterator<Item = usize>) -> Result<Program, SshConfigError> {
        let (mut steps, mut cut) = (Vec::new(), HashSet::new());
        let mut budget = MAX_BYTES;
        for file in roots {
            steps.push(Step::new(Op::File, file, 0));
            self.emit(file, &mut Vec::new(), &mut steps, &mut cut, &mut budget)?;
        }
        link(&mut steps);
        let asks = |t: &Test| t.subject == Subject::Final && !t.negated;
        let twice = steps
            .iter()
            .any(|s| matches!(&s.op, Op::Match(tests) if tests.iter().any(asks)));
        let directory = self.system_dir.is_some();
        if !directory {
            cut.retain(|(file, ..)| *file < self.users)
        }
        Ok(Program {
            steps,
            twice,
            cut,
            directory,
        })
    }

    fn emit(
        &self,
        file: usize,
        chain: &mut Vec<usize>,
        steps: &mut Vec<Step>,
        cut: &mut HashSet<(usize, u32, String)>,
        budget: &mut usize,
    ) -> Result<(), SshConfigError> {
        if self.system_dir.is_some() {
            // Expanded snapshots are bounded too. Repeated includes can
            // otherwise multiply even a short list of physical files.
            *budget = budget
                .checked_sub(self.files[file].content.len())
                .ok_or(SshConfigError::TooLarge)?;
        }
        chain.push(file);
        let push = |steps: &mut Vec<Step>, op, line| {
            steps.push(Step::new(op, file, line));
            if steps.len() > MAX_STEPS {
                return Err(SshConfigError::TooLarge);
            }
            Ok(())
        };
        if self.system_dir.is_some() && std::str::from_utf8(&self.files[file].content).is_err() {
            push(steps, Op::Bad("Encoding"), 0)?;
        }
        for (n, line) in &self.lines[file] {
            let op = match line {
                Line::Host(patterns) => Op::Host(patterns.clone()),
                Line::Match(args) => Op::Match(tests(args)),
                // Without a wildcard it was about the hosts it names, and those are not listed.
                Line::Bad("Host", rest) if !rest.contains(['*', '?', '!']) => Op::Host(vec![]),
                Line::Bad("Host" | "Match", _) => Op::Match(vec![Test::new(Subject::Broken)]),
                Line::Set(keyword, value) => Op::Set(keyword, value.clone()),
                Line::Paths(keyword, paths) if self.system_dir.is_some() => {
                    Op::Paths(keyword, paths.clone())
                }
                Line::Paths(keyword, paths) => Op::Set(keyword, paths.join(" ")),
                Line::Bad(keyword, _) => Op::Bad(keyword),
                Line::Unknown(keyword) if self.system_dir.is_some() => {
                    Op::Unknown(keyword.to_ascii_lowercase())
                }
                Line::Unknown(_) => continue,
                Line::Include(args) => {
                    for arg in args {
                        let found = self.selection(arg, chain);
                        let too_deep = chain.len() == MAX_DEPTH
                            && found.as_ref().is_some_and(|v| !v.is_empty());
                        if too_deep || self.system_dir.is_some() && found.is_none() {
                            cut.insert((file, *n, arg.clone()));
                            if self.system_dir.is_some() {
                                push(steps, Op::Bad("Include"), *n)?;
                            }
                            continue;
                        }
                        for inner in found.unwrap_or_default() {
                            push(steps, Op::Enter, *n)?;
                            self.emit(inner, chain, steps, cut, budget)?;
                            push(steps, Op::Leave, *n)?;
                        }
                    }
                    continue;
                }
            };
            push(steps, op, *n)?;
        }
        chain.pop();
        Ok(())
    }
}

impl Step {
    /// About how much work it is to go past it.
    pub fn weight(&self) -> usize {
        let one = |text: &String| 1 + text.len() / 64;
        1 + match &self.op {
            Op::Host(patterns) => patterns.iter().map(one).sum(),
            Op::Match(tests) => tests.iter().map(|t| one(&t.patterns)).sum(),
            _ => 0,
        }
    }

    fn new(op: Op, file: usize, line: u32) -> Self {
        Self {
            op,
            file,
            line,
            after: 0,
        }
    }
}

/// Points each block to the end of it, past the files it includes.
fn link(steps: &mut [Step]) {
    let mut ends = vec![steps.len()];
    for i in (0..steps.len()).rev() {
        let end = ends.last_mut().expect("balanced");
        match steps[i].op {
            Op::Leave => ends.push(i),
            Op::Enter => {
                ends.pop();
            }
            Op::File => *end = i,
            Op::Host(_) | Op::Match(_) => {
                steps[i].after = *end;
                *end = i;
            }
            _ => {}
        }
    }
}

impl Test {
    fn new(subject: Subject) -> Self {
        Self {
            negated: false,
            subject,
            patterns: String::new(),
        }
    }
}

fn tests(args: &[String]) -> Vec<Test> {
    let mut out = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let (negated, arg) = match arg.strip_prefix('!') {
            Some(rest) => (true, rest),
            None => (false, arg.as_str()),
        };
        let (name, value) = match arg.split_once('=') {
            Some((name, value)) => (name, Some(value.to_owned())),
            None => (arg, None),
        };
        let name = name.to_ascii_lowercase();
        let mut test = Test::new(match name.as_str() {
            "all" => Subject::All,
            "final" => Subject::Final,
            "canonical" => Subject::Canonical,
            "host" => Subject::Host,
            "originalhost" => Subject::OriginalHost,
            "user" => Subject::User,
            "localuser" => Subject::LocalUser,
            "tagged" => Subject::Tagged,
            "command" => Subject::Command,
            "sessiontype" => Subject::SessionType,
            "exec" | "localnetwork" | "version" => Subject::Unanswered(format!("Match {name}")),
            _ => Subject::Broken,
        });
        test.negated = negated;
        match test.subject {
            Subject::All => {
                // Whatever comes after it is not looked at.
                out.push(test);
                break;
            }
            Subject::Final | Subject::Canonical => {}
            _ => match value.or_else(|| args.next().cloned()) {
                Some(value) => test.patterns = value,
                None => test.subject = Subject::Broken,
            },
        }
        out.push(test);
    }
    out
}

#[test]
fn missing_uses_the_scanned_selection_for_bracket_patterns() {
    let files = [
        SshConfigFile {
            name: "/home/.ssh/config".into(),
            content: b"Include [a-z]*.conf".to_vec(),
        },
        SshConfigFile {
            name: "/home/.ssh/a.conf".into(),
            content: b"Host sample".to_vec(),
        },
    ];
    let context = SshConfigContext {
        home: "/home".into(),
        ..Default::default()
    };
    let mut matches = SshConfigMatches::default();
    matches
        .user
        .insert("/home/.ssh/[a-z]*.conf".into(), vec![1]);
    let mut sources = Sources::read(&files, &context).unwrap();
    sources.directory("/etc/ssh", Some(&matches)).unwrap();
    assert_eq!(sources.missing(), 0);
}
