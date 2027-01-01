//! Module for parsing and analyzing Debian sbuild logs.
//!
//! This module provides functionality for parsing Debian sbuild logs, extracting
//! structured information from them, and identifying common build failures.
//! It can analyze logs for issues like dependency problems, space issues,
//! compilation errors, and other common build failures.

use crate::common::find_build_failure_description;
use crate::lines::Lines;
use crate::problems::common::{ChrootNotFound, NoSpaceOnDevice, PatchApplicationFailed};
use crate::problems::debian::*;
use crate::r#match::{first_match, Error, RegexLineMatcher};
use crate::regex_line_matcher;
use crate::{Failure, Match, Problem};
use debversion::Version;
use serde::ser::{Serialize, SerializeStruct, Serializer};
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::iter::Iterator;
use std::str::FromStr;
use std::time::Duration;

/// A failure found in a particular section of an sbuild log.
#[derive(Debug)]
pub struct SectionFailure<'a> {
    /// Title of the section that was analyzed, if any.
    pub section: Option<&'a str>,
    /// The failure found in that section, if any.
    pub failure: Option<Failure>,
}

/// Finds the failed stage in sbuild log lines.
///
/// This function searches for a line starting with "Fail-Stage: " and returns
/// the stage value if found.
///
/// # Arguments
/// * `lines` - The log lines to search
///
/// # Returns
/// An optional reference to the failed stage string
pub fn find_failed_stage<'a>(lines: &'a [&'a str]) -> Option<&'a str> {
    for line in lines {
        if let Some(value) = line.strip_prefix("Fail-Stage: ") {
            return Some(value.trim());
        }
    }
    None
}

/// Summary information extracted from an sbuild log.
///
/// This structure contains metadata about a build extracted from an sbuild log,
/// including build times, architectures, package information, and failure details.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    /// The architecture the package was built for.
    build_architecture: Option<String>,

    /// The type of build (e.g., binary, source).
    build_type: Option<String>,

    /// How long the build process took.
    build_time: Option<Duration>,

    /// Disk space used by the build.
    build_space: Option<Space>,

    /// The architecture of the host system.
    host_architecture: Option<String>,

    /// How long package installation took.
    install_time: Option<Duration>,

    /// Output from lintian, if available.
    lintian: Option<String>,

    /// The name of the package being built.
    package: Option<String>,

    /// How long the packaging step took.
    package_time: Option<Duration>,

    /// The target distribution (e.g., unstable, bullseye).
    distribution: Option<String>,

    /// The stage at which the build failed, if applicable.
    fail_stage: Option<String>,

    /// Job identifier.
    job: Option<String>,

    /// Autopkgtest information, if available.
    autopkgtest: Option<String>,

    /// The version of the source package.
    source_version: Option<Version>,

    /// The machine architecture.
    machine_architecture: Option<String>,

    /// The final status of the build (e.g., successful, failed).
    status: Option<String>,

    /// Disk space information.
    space: Option<Space>,

    /// The version of the built package.
    version: Option<Version>,
}

/// Representation of disk space information.
///
/// This enum represents disk space information, either as a byte count
/// or indicating that space information is not available.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Space {
    /// Indicates that space information is not available.
    NotAvailable,

    /// Space in bytes.
    Bytes(u64),
}

impl std::str::FromStr for Space {
    type Err = std::num::ParseIntError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s == "n/a" {
            Ok(Space::NotAvailable)
        } else {
            Ok(Space::Bytes(s.parse()?))
        }
    }
}

/// Parses sbuild summary information from log lines.
///
/// This function extracts metadata about a build from sbuild log lines,
/// such as build times, architectures, package information, and status.
///
/// # Arguments
/// * `lines` - The log lines to parse
///
/// # Returns
/// A `Summary` structure containing the extracted information, or an error
/// if a value could not be parsed
pub fn parse_summary(lines: &[&str]) -> Result<Summary, Error> {
    let mut build_architecture = None;
    let mut build_type = None;
    let mut build_time = None;
    let mut build_space = None;
    let mut host_architecture = None;
    let mut install_time = None;
    let mut lintian = None;
    let mut package = None;
    let mut distribution = None;
    let mut job = None;
    let mut autopkgtest = None;
    let mut status = None;
    let mut package_time = None;
    let mut source_version = None;
    let mut machine_architecture = None;
    let mut fail_stage = None;
    let mut space = None;
    let mut version = None;
    for (offset, line) in lines.iter().enumerate() {
        if line.trim() == "" {
            continue;
        }
        // sbuild's closing lines follow a line of dashes.
        if line.trim().chars().all(|c| c == '-') {
            break;
        }
        if let Some((key, value)) = line.trim_end().split_once(": ") {
            let value = value.trim();
            let secs = || parse_summary_value(key, value, offset).map(Duration::from_secs);
            match key {
                "Fail-Stage" => fail_stage = Some(value.to_string()),
                "Build Architecture" => build_architecture = Some(value.to_string()),
                "Build Type" => build_type = Some(value.to_string()),
                "Build-Time" => build_time = Some(secs()?),
                "Build-Space" => build_space = Some(parse_summary_value(key, value, offset)?),
                "Host Architecture" => host_architecture = Some(value.to_string()),
                "Install-Time" => install_time = Some(secs()?),
                "Lintian" => lintian = Some(value.to_string()),
                "Package" => package = Some(value.to_string()),
                "Package-Time" => package_time = Some(secs()?),
                "Source-Version" => source_version = Some(parse_summary_value(key, value, offset)?),
                "Job" => job = Some(value.to_string()),
                "Machine Architecture" => machine_architecture = Some(value.to_string()),
                "Distribution" => distribution = Some(value.to_string()),
                "Autopkgtest" => autopkgtest = Some(value.to_string()),
                "Status" => status = Some(value.to_string()),
                "Space" => space = Some(parse_summary_value(key, value, offset)?),
                "Version" => version = Some(parse_summary_value(key, value, offset)?),
                n => {
                    log::warn!("Unknown key in summary: {}", n);
                }
            }
        } else {
            log::warn!("Unknown line in summary: {}", line);
        }
    }
    Ok(Summary {
        build_architecture,
        build_type,
        build_time,
        build_space,
        host_architecture,
        install_time,
        lintian,
        package,
        package_time,
        distribution,
        fail_stage,
        job,
        autopkgtest,
        source_version,
        machine_architecture,
        status,
        space,
        version,
    })
}

fn parse_summary_value<T>(key: &str, value: &str, offset: usize) -> Result<T, Error>
where
    T: FromStr,
    T::Err: std::error::Error + Send + Sync + 'static,
{
    value.parse().map_err(|e| {
        Error::with_source(format!("invalid {} in summary: {:?}", key, value), e).at_offset(offset)
    })
}

/// Structure representing a parsed sbuild log file.
///
/// This structure contains the parsed sections of an sbuild log file,
/// allowing for easy access to different parts of the build log.
#[derive(Debug, Clone)]
pub struct SbuildLog(pub Vec<SbuildLogSection>);

impl SbuildLog {
    /// Get the first section with the given title, if it exists.
    ///
    /// Match is case-insensitive: real sbuild emits title-case
    /// section headers (`"Build"`, `"Fetch source files"`,
    /// `"Cleanup"`, …) but the per-stage `find_failure_*` helpers
    /// historically passed lowercase tags here, so every lookup
    /// silently returned `None` and the matching failure-pinpoint
    /// logic never ran. Callers that need exact-case matching can
    /// iterate [`Self::sections`] and compare titles directly.
    pub fn get_section(&self, title: Option<&str>) -> Option<&SbuildLogSection> {
        match title {
            None => self.0.iter().find(|s| s.title.is_none()),
            Some(needle) => self.0.iter().find(|s| {
                s.title
                    .as_deref()
                    .map(|t| t.eq_ignore_ascii_case(needle))
                    .unwrap_or(false)
            }),
        }
    }

    /// Get the lines of a section, if it exists.
    pub fn get_section_lines(&self, title: Option<&str>) -> Option<Vec<&str>> {
        self.get_section(title).map(|s| s.lines())
    }

    /// Get the titles of sections
    pub fn section_titles(&self) -> Vec<&str> {
        self.0.iter().filter_map(|s| s.title.as_deref()).collect()
    }

    /// Get the failed stage, if it is provided
    pub fn get_failed_stage(&self) -> Result<Option<String>, Error> {
        Ok(self.summary()?.and_then(|summary| summary.fail_stage))
    }

    /// Iterate ove the sections
    pub fn sections(&self) -> impl Iterator<Item = &SbuildLogSection> {
        self.0.iter()
    }

    /// Get the summary information from the log.
    ///
    /// This method extracts and parses the Summary section of the log
    /// if it exists.
    ///
    /// # Returns
    /// An optional `Summary` structure containing build metadata, or an error
    /// if the Summary section could not be parsed
    pub fn summary(&self) -> Result<Option<Summary>, Error> {
        self.get_section_lines(Some("Summary"))
            .map(|lines| parse_summary(lines.as_slice()))
            .transpose()
    }
}

impl<F: std::io::Read> TryFrom<BufReader<F>> for SbuildLog {
    type Error = std::io::Error;

    fn try_from(reader: BufReader<F>) -> Result<Self, Self::Error> {
        Ok(SbuildLog(parse_sbuild_log(reader)?.collect()))
    }
}

impl TryFrom<File> for SbuildLog {
    type Error = std::io::Error;

    fn try_from(f: File) -> Result<Self, Self::Error> {
        let reader = BufReader::new(f);
        reader.try_into()
    }
}

impl FromStr for SbuildLog {
    type Err = std::io::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        BufReader::new(s.as_bytes()).try_into()
    }
}

/// A section of an sbuild log file.
///
/// This structure represents a section of an sbuild log file, identified by
/// its title, line offsets, and content.
#[derive(Debug, Clone)]
pub struct SbuildLogSection {
    /// The title of the section, if any.
    pub title: Option<String>,

    /// The starting and ending line offsets of the section in the original log.
    pub offsets: (usize, usize),

    /// The lines of text in the section.
    pub lines: Vec<String>,
}

impl SbuildLogSection {
    /// Returns the lines in this section as string slices.
    ///
    /// # Returns
    /// A vector of string slices, one for each line in the section
    pub fn lines(&self) -> Vec<&str> {
        self.lines.iter().map(|x| x.as_str()).collect()
    }
}

/// Strip the right-aligned timestamp sbuild stamps onto section
/// headers. `Title      <padding>      Wed, 29 Apr 2026 ...`
/// becomes just `Title`. Returns the input unchanged when no
/// timestamp suffix matches (older sbuild releases — and the
/// in-tree fixture log — emit headers without one).
fn strip_section_header_timestamp(raw: &str) -> &str {
    // RFC2822-ish: `Wkd, dd Mon YYYY HH:MM:SS [+-]HHMM`. Anchor
    // the match so we only ever strip a trailing timestamp that
    // sits at the end of the title, never one that happens to
    // appear inside the title proper.
    static TIMESTAMP_RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = TIMESTAMP_RE.get_or_init(|| {
        regex::Regex::new(
            r"\s+[A-Z][a-z]{2},\s+\d{1,2}\s+[A-Z][a-z]{2}\s+\d{4}\s+\d{2}:\d{2}:\d{2}\s+[+-]\d{4}$",
        )
        .unwrap()
    });
    if let Some(m) = re.find(raw) {
        raw[..m.start()].trim_end()
    } else {
        raw
    }
}

/// Parses an sbuild log file into sections.
///
/// This function reads an sbuild log file and divides it into sections based on
/// the standard sbuild section formatting with separator lines.
///
/// # Arguments
/// * `reader` - A buffered reader providing access to the log file
///
/// # Returns
/// An iterator over the sections found in the log file, or an error if
/// reading from `reader` failed
pub fn parse_sbuild_log<R: BufRead>(
    mut reader: R,
) -> std::io::Result<impl Iterator<Item = SbuildLogSection>> {
    let mut begin_offset = 0;
    let mut lines = Vec::new();
    let mut title: Option<String> = None;

    // Separator line (78 '-' characters, bookended by '+').
    let sep = "+".to_string() + &"-".repeat(78) + "+";
    let mut lineno = 0;

    // We'll store our sections in this Vec and return it as an iterator at the end.
    let mut sections = Vec::new();

    loop {
        let mut line = String::new();

        // Read a line from the file. Break if EOF.
        if reader.read_line(&mut line)? == 0 {
            break;
        }

        lineno += 1;

        // Trim trailing whitespace and newline characters.
        let line_trimmed = line.trim().to_string();

        if line_trimmed == sep {
            // Read next two lines
            let mut l1 = String::new();
            let mut l2 = String::new();

            reader.read_line(&mut l1)?;
            reader.read_line(&mut l2)?;

            lineno += 2;

            // Trim trailing whitespace and newline characters.
            let l1_trimmed = l1.trim();
            let l2_trimmed = l2.trim();

            if l1_trimmed.starts_with('|') && l1_trimmed.ends_with('|') && l2_trimmed == sep {
                let mut end_offset = lineno - 3;

                // Drop trailing empty lines
                while lines.last() == Some(&"\n".to_string()) {
                    lines.pop();
                    end_offset -= 1;
                }

                if !lines.is_empty() {
                    // The unwrap_or_else is to provide a default value in case 'title' is None.
                    sections.push(SbuildLogSection {
                        title: std::mem::take(&mut title),
                        offsets: (begin_offset, end_offset),
                        lines: std::mem::take(&mut lines),
                    });
                }

                // Strip the right-aligned RFC2822-ish timestamp
                // sbuild appends to most section headers (e.g.
                // `| Build      Wed, 29 Apr 2026 15:17:54 +0000 |`).
                // Without this the title becomes the literal
                // padded string and `get_section("Build")` misses
                // every section sbuild produced after the first
                // one. Older sbuild releases emit the bare title
                // — the regex either matches or it doesn't, so
                // untimestamped titles fall through unchanged.
                let raw = l1_trimmed.trim_matches('|').trim();
                title = Some(strip_section_header_timestamp(raw).to_string());
                begin_offset = lineno;
            } else {
                lines.push(line);
                lines.push(l1);
                lines.push(l2);
            }
        } else {
            lines.push(line);
        }
    }

    // Generate the final section.
    sections.push(SbuildLogSection {
        title,
        offsets: (begin_offset, lineno),
        lines,
    });

    // Return the sections as an iterator.
    Ok(sections.into_iter())
}

/// Represents a failure in an sbuild log.
///
/// This structure contains information about a build failure, including
/// the stage where it failed, a description of the failure, and the
/// specific problem that caused the failure.
pub struct SbuildFailure {
    /// The build stage where the failure occurred (e.g., "unpack", "build").
    pub stage: Option<String>,

    /// A human-readable description of the failure.
    pub description: Option<String>,

    /// The specific problem that caused the failure.
    pub error: Option<Box<dyn Problem>>,

    /// The phase of the build process where the failure occurred.
    pub phase: Option<Phase>,

    /// The log section containing the failure.
    pub section: Option<SbuildLogSection>,

    /// The matched text identifying the failure.
    pub r#match: Option<Box<dyn Match>>,
}

impl Serialize for SbuildFailure {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut state = serializer.serialize_struct("SbuildFailure", 6)?;
        state.serialize_field("stage", &self.stage)?;
        state.serialize_field("phase", &self.phase)?;
        state.serialize_field(
            "section",
            &self.section.as_ref().map(|s| s.title.as_deref()),
        )?;
        state.serialize_field(
            "origin",
            &self.r#match.as_ref().map(|m| m.origin().as_str()),
        )?;
        state.serialize_field(
            "lineno",
            &self
                .section
                .as_ref()
                .zip(self.r#match.as_ref())
                .map(|(s, m)| s.offsets.0 + m.lineno()),
        )?;
        if let Some(error) = &self.error {
            state.serialize_field("kind", &error.kind())?;
            state.serialize_field("details", &error.json())?;
        }
        state.end()
    }
}

impl std::fmt::Display for SbuildFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(stage) = &self.stage {
            write!(f, "Failed at stage: {}", stage)?;
        }
        if let Some(description) = &self.description {
            write!(f, " ({})", description)?;
        }
        Ok(())
    }
}

lazy_static::lazy_static! {
    // The preamble rules are split around the hand-written checks in
    // find_preamble_failure_description, to keep the order they are tried in.
    static ref PREAMBLE_MATCHERS_A: [Box<RegexLineMatcher>; 6] = [
        regex_line_matcher!(
            r"dpkg-source: error: detected ([0-9]+) unwanted binary file.*",
            |_| Ok(Some(Box::new(DpkgUnwantedBinaryFiles)))
        ),
        regex_line_matcher!(
            "dpkg-source: error: cannot read (.*/debian/control): No such file or directory",
            |c| Ok(Some(Box::new(MissingControlFile { path: c[1].into() })))
        ),
        regex_line_matcher!(
            "dpkg-source: error: .*: No space left on device",
            |_| Ok(Some(Box::new(NoSpaceOnDevice)))
        ),
        regex_line_matcher!(
            "tar: .*: Cannot write: No space left on device",
            |_| Ok(Some(Box::new(NoSpaceOnDevice)))
        ),
        regex_line_matcher!(
            "dpkg-source: error: cannot represent change to (.*): binary file contents changed",
            |c| Ok(Some(Box::new(DpkgBinaryFileChanged {
                files: vec![c[1].to_string()],
            })))
        ),
        regex_line_matcher!(
            r"dpkg-source: error: source package format \'(.*)\' is not supported: Can\'t locate (.*) in \@INC \(you may need to install the (.*) module\) \(\@INC (?:contains|entries checked): (.*)\) at \(eval [0-9]+\) line [0-9]+\.",
            |c| Ok(Some(Box::new(SourceFormatUnsupported {
                source_format: c[1].to_string(),
            })))
        ),
    ];
    static ref PREAMBLE_MATCHERS_B: [Box<RegexLineMatcher>; 4] = [
        regex_line_matcher!(
            r"Patch (.*) does not apply \(enforce with -f\)",
            |c| {
                let patchname = &c[1];
                let patchname = patchname.rsplit_once('/').map_or(patchname, |(_, n)| n);
                Ok(Some(Box::new(PatchApplicationFailed {
                    patchname: patchname.to_string(),
                })))
            }
        ),
        regex_line_matcher!(
            r"dpkg-source: error: LC_ALL=C patch .* --reject-file=- < .*\/debian\/patches\/([^ ]+) subprocess (?:returned|failed with) exit status 1",
            |c| Ok(Some(Box::new(PatchApplicationFailed {
                patchname: c[1].to_string(),
            })))
        ),
        regex_line_matcher!(
            "dpkg-source: error: can't build with source format '(.*)': (.*)",
            |c| Ok(Some(Box::new(SourceFormatUnbuildable {
                source_format: c[1].to_string(),
                reason: c[2].to_string(),
            })))
        ),
        regex_line_matcher!(
            "dpkg-source: error: cannot read (.*): No such file or directory",
            |c| Ok(Some(Box::new(PatchFileMissing { path: c[1].into() })))
        ),
    ];
    static ref PREAMBLE_MATCHERS_C: [Box<RegexLineMatcher>; 2] = [
        regex_line_matcher!(
            "breezy.errors.NoSuchRevision: (.*) has no revision b'(.*)'",
            |c| Ok(Some(Box::new(MissingRevision {
                revision: c[2].as_bytes().to_vec(),
            })))
        ),
        regex_line_matcher!(
            r"fatal: ambiguous argument \'(.*)\': unknown revision or path not in the working tree.",
            |c| Ok(Some(Box::new(PristineTarTreeMissing {
                treeish: c[1].to_string(),
            })))
        ),
    ];
}

/// Searches for build failure descriptions in the preamble of a log file.
///
/// This function looks for various error patterns in the preamble section of a build log,
/// such as dpkg-source errors, local changes, unrepresentable changes, and patch failures.
///
/// # Arguments
/// * `lines` - The log lines to search
///
/// # Returns
/// The failure, if one was found
pub fn find_preamble_failure_description(lines: &[&str]) -> Result<Option<Failure>, Error> {
    let mut ret = None;
    for (lineno, line) in lines.enumerate_backward(Some(100)) {
        let line = line.trim_end_matches('\n');
        if let Some((_, diff_file)) = lazy_regex::regex_captures!(
            "dpkg-source: error: aborting due to unexpected upstream changes, see (.*)",
            line
        ) {
            let files = lines[..lineno]
                .iter()
                .rev()
                .map(|l| l.trim_end_matches('\n'))
                .take_while(|l| {
                    *l != "dpkg-source: info: local changes detected, the modified files are:"
                })
                .map(|l| l.trim().to_string())
                .collect();
            let err = Some(Box::new(DpkgSourceLocalChanges {
                diff_file: Some(diff_file.to_string()),
                files: Some(files),
            }) as Box<dyn Problem>);
            return Ok(Some(Failure::at_line(lines, lineno, "direct regex", err)));
        }
        if line == "dpkg-source: error: unrepresentable changes to source" {
            return Ok(Some(Failure::at_line(
                lines,
                lineno,
                "direct match",
                Some(Box::new(DpkgSourceUnrepresentableChanges)),
            )));
        }
        if let Some(problem) = first_match(&PREAMBLE_MATCHERS_A[..], line)? {
            return Ok(Some(Failure::at_line(
                lines,
                lineno,
                "direct regex",
                problem,
            )));
        }
        if let Some((_, reason)) =
            lazy_regex::regex_captures!("E: Failed to package source directory (.*)", line)
        {
            // sbuild's summary: only used when no line above it says what went wrong
            if ret.is_none() {
                ret = Some(Failure::at_line(
                    lines,
                    lineno,
                    "direct regex",
                    Some(Box::new(DpkgSourcePackFailed {
                        reason: reason.to_string(),
                    })),
                ));
            }
            continue;
        }

        if let Some((_, _path)) =
            lazy_regex::regex_captures!("E: Bad version unknown in (.*)", line)
        {
            if lineno >= 2 && lines[lineno - 1].starts_with("LINE: ") {
                if let Some((_, version, reason)) = lazy_regex::regex_captures!(
                    r"dpkg-parsechangelog: warning: .*\(l[0-9]+\): version \'(.*)\' is invalid: (.*)",
                    lines[lineno - 2]
                ) {
                    return Ok(Some(Failure::at_line(
                        lines,
                        lineno,
                        "direct regex",
                        Some(Box::new(DpkgBadVersion {
                            version: version.to_string(),
                            reason: Some(reason.to_string()),
                        })),
                    )));
                }
            }
        }

        if let Some(problem) = first_match(&PREAMBLE_MATCHERS_B[..], line)? {
            return Ok(Some(Failure::at_line(
                lines,
                lineno,
                "direct regex",
                problem,
            )));
        }
        if let Some((_, patchname)) = lazy_regex::regex_captures!(
            r"dpkg-source: info: if patch '([^']+)' is correctly applied by quilt, use 'quilt refresh' to update it",
            line
        ) {
            // Printed for any failure applying a patch: only used if no error line follows
            if !lines[lineno + 1..]
                .iter()
                .any(|l| l.starts_with("dpkg-source: error: "))
            {
                ret = Some(Failure::at_line(
                    lines,
                    lineno,
                    "direct regex",
                    Some(Box::new(PatchApplicationFailed {
                        patchname: patchname.to_string(),
                    })),
                ));
            }
            continue;
        }
        if let Some((_, format, msg)) = lazy_regex::regex_captures!(
            "dpkg-source: error: source package format '(.*)' is not supported: (.*)",
            line
        ) {
            let p = find_build_failure_description(&[msg])?
                .and_then(|f| f.problem)
                .unwrap_or_else(|| {
                    Box::new(SourceFormatUnsupported {
                        source_format: format.to_string(),
                    }) as Box<dyn Problem>
                });
            return Ok(Some(Failure::at_line(
                lines,
                lineno,
                "direct regex",
                Some(p),
            )));
        }
        if let Some(problem) = first_match(&PREAMBLE_MATCHERS_C[..], line)? {
            return Ok(Some(Failure::at_line(
                lines,
                lineno,
                "direct regex",
                problem,
            )));
        }

        if let Some((_, msg)) = lazy_regex::regex_captures!("dpkg-source: error: (.*)", line) {
            ret = Some(Failure::at_line(
                lines,
                lineno,
                "direct regex",
                Some(Box::new(DpkgSourcePackFailed {
                    reason: msg.to_string(),
                })),
            ));
        }
    }

    Ok(ret)
}

/// The phase of the build process where a failure occurred.
///
/// This enum represents the different phases of the build process
/// that can be identified when analyzing a build failure.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Phase {
    /// Autopkgtest phase with a test name.
    #[serde(rename = "autopkgtest")]
    AutoPkgTest(String),

    /// Main build phase.
    #[serde(rename = "build")]
    Build,

    /// Build environment setup phase.
    #[serde(rename = "build-env")]
    BuildEnv,

    /// Session creation phase.
    #[serde(rename = "create-session")]
    CreateSession,

    /// Source unpack phase (dpkg-source extract / repack).
    #[serde(rename = "unpack")]
    Unpack,

    /// `apt-get update` phase before package installation.
    #[serde(rename = "apt-get-update")]
    AptGetUpdate,
}

impl std::fmt::Display for Phase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Phase::AutoPkgTest(s) => write!(f, "autopkgtest: {}", s),
            Phase::Build => write!(f, "build"),
            Phase::BuildEnv => write!(f, "build-env"),
            Phase::CreateSession => write!(f, "create-session"),
            Phase::Unpack => write!(f, "unpack"),
            Phase::AptGetUpdate => write!(f, "apt-get-update"),
        }
    }
}

/// Default number of lines to look back when searching for build information.
pub const DEFAULT_LOOK_BACK: usize = 50;

/// Strips the unnecessary tail from build logs and extracts file contents.
///
/// This function removes boilerplate content from the end of build logs and
/// extracts content labeled with "==> FILE <==".
///
/// # Arguments
/// * `lines` - The log lines to process
/// * `look_back` - Optional number of lines to look back when searching for build end markers
///
/// # Returns
/// A tuple containing:
/// * The trimmed log body
/// * A map of file names to their contents
pub fn strip_build_tail<'a>(
    lines: &'a [&'a str],
    look_back: Option<usize>,
) -> (&'a [&'a str], HashMap<&'a str, &'a [&'a str]>) {
    let look_back = look_back.unwrap_or(DEFAULT_LOOK_BACK);

    let mut interesting_lines: &'_ [&'a str] = lines;

    // Strip off useless tail
    for (i, line) in lines.enumerate_tail_forward(look_back) {
        if line.starts_with("Build finished at ") {
            interesting_lines = &lines[..i];
            if let Some(last_line) = interesting_lines.last() {
                if last_line == &("-".repeat(80)) {
                    interesting_lines = &interesting_lines[..interesting_lines.len() - 1];
                }
            }
            break;
        }
    }

    let mut files: HashMap<&'a str, &'a [&'a str]> = std::collections::HashMap::new();
    let mut body: &'a [&'a str] = interesting_lines;
    let mut current_file = None;
    let mut current_contents: &[&str] = &[];
    let mut start = 0;

    for (i, line) in interesting_lines.iter().enumerate() {
        if let Some((_, header)) = lazy_regex::regex_captures!(r"==> (.*) <==", line) {
            if let Some(current_file) = current_file {
                files.insert(current_file, current_contents);
            } else {
                body = current_contents;
            }
            current_file = Some(header);
            current_contents = &[];
            start = i + 1;
            continue;
        } else {
            current_contents = &interesting_lines[start..i + 1];
        }
    }
    if let Some(current_file) = current_file {
        files.insert(current_file, current_contents);
    } else {
        body = current_contents;
    }

    (body, files)
}

/// Analyzes log sections to find failures in the fetch source stage.
///
/// This function examines the log for errors that occurred during the "fetch source files"
/// stage of an sbuild build process.
///
/// # Arguments
/// * `sbuildlog` - The parsed sbuild log to analyze
/// * `failed_stage` - The stage name that failed
///
/// # Returns
/// An optional SbuildFailure structure with information about the failure
pub fn find_failure_fetch_src(
    sbuildlog: &SbuildLog,
    failed_stage: &str,
) -> Result<Option<SbuildFailure>, Error> {
    let section = if let Some(section) = sbuildlog.get_section(Some("fetch source files")) {
        section
    } else {
        log::warn!("expected section: fetch source files");
        return Ok(None);
    };
    let section_lines = section.lines();
    let section_lines = match section_lines.split_first() {
        Some((first, rest)) if first.trim().is_empty() => rest,
        _ => &section_lines[..],
    };
    if section_lines.len() == 1 && section_lines[0].starts_with("E: Could not find ") {
        let Some(lines) = sbuildlog.get_section_lines(None) else {
            return Ok(None);
        };
        let (r#match, error) = Failure::split(find_preamble_failure_description(&lines)?);
        return Ok(Some(SbuildFailure {
            stage: Some("unpack".to_string()),
            description: error.as_ref().map(|x| x.to_string()),
            error,
            section: Some(section.clone()),
            r#match,
            phase: None,
        }));
    }
    let (r#match, error) = Failure::split(crate::apt::find_apt_get_failure(&section.lines()));
    let description = format!("build failed stage {}", failed_stage);
    Ok(Some(SbuildFailure {
        stage: Some(failed_stage.to_string()),
        description: Some(description),
        error,
        phase: None,
        section: Some(section.clone()),
        r#match,
    }))
}

/// Analyzes log sections to find failures in the session creation stage.
///
/// This function examines the log for errors that occurred during the "create-session"
/// stage of an sbuild build process, such as chroot not found errors.
///
/// # Arguments
/// * `sbuildlog` - The parsed sbuild log to analyze
/// * `failed_stage` - The stage name that failed
///
/// # Returns
/// An optional SbuildFailure structure with information about the failure
pub fn find_failure_create_session(
    sbuildlog: &SbuildLog,
    failed_stage: &str,
) -> Option<SbuildFailure> {
    let section = sbuildlog.get_section(None)?;
    let (r#match, error) = Failure::split(find_creation_session_error(&section.lines()));
    let phase = Phase::CreateSession;
    let description = format!("build failed stage {}", failed_stage);
    Some(SbuildFailure {
        stage: Some(failed_stage.to_owned()),
        description: Some(description),
        error,
        phase: Some(phase),
        section: Some(section.clone()),
        r#match,
    })
}

/// Searches for errors that occur during session creation.
///
/// This function examines log lines to find errors related to session creation,
/// such as chroot not found or disk space issues.
///
/// # Arguments
/// * `lines` - The log lines to search
///
/// # Returns
/// The failure, if one was found
pub fn find_creation_session_error(lines: &[&str]) -> Option<Failure> {
    let mut ret = None;
    for (i, line) in lines.enumerate_backward(None) {
        if line.starts_with("E: ") {
            ret = Some(Failure::at_line(lines, i, "direct regex", None));
        }
        if let Some((_, distribution, architecture)) = lazy_regex::regex_captures!(
            "E: Chroot for distribution (.*), architecture (.*) not found\n",
            line
        ) {
            ret = Some(Failure::at_line(
                lines,
                i,
                "direct regex",
                Some(Box::new(ChrootNotFound {
                    chroot: format!("{}-{}-sbuild", distribution, architecture),
                })),
            ));
        }
        if line.ends_with(": No space left on device\n") {
            return Some(Failure::at_line(
                lines,
                i,
                "direct regex",
                Some(Box::new(NoSpaceOnDevice)),
            ));
        }
    }

    ret
}

/// Analyzes log sections to find failures in the unpack stage.
///
/// This function examines the log for errors that occurred during the "unpack"
/// stage of an sbuild build process.
///
/// # Arguments
/// * `sbuildlog` - The parsed sbuild log to analyze
/// * `failed_stage` - The stage name that failed
///
/// # Returns
/// An optional SbuildFailure structure with information about the failure
pub fn find_failure_unpack(
    sbuildlog: &SbuildLog,
    failed_stage: &str,
) -> Result<Option<SbuildFailure>, Error> {
    let section = sbuildlog.get_section(Some("build"));
    if let Some(section) = section {
        let (r#match, error) = Failure::split(find_preamble_failure_description(&section.lines())?);
        if let Some(error) = error {
            return Ok(Some(SbuildFailure {
                stage: Some(failed_stage.to_string()),
                description: Some(error.to_string()),
                error: Some(error),
                section: Some(section.clone()),
                r#match,
                phase: Some(Phase::Unpack),
            }));
        }
    }
    let description = format!("build failed stage {}", failed_stage);
    Ok(Some(SbuildFailure {
        stage: Some(failed_stage.to_string()),
        description: Some(description),
        error: None,
        phase: Some(Phase::Unpack),
        section: section.cloned(),
        r#match: None,
    }))
}

/// Analyzes log sections to find failures in the build stage.
///
/// This function examines the log for errors that occurred during the main "build"
/// stage of an sbuild build process, looking for compilation errors and other build issues.
///
/// # Arguments
/// * `sbuildlog` - The parsed sbuild log to analyze
/// * `failed_stage` - The stage name that failed
///
/// # Returns
/// An optional SbuildFailure structure with information about the failure
pub fn find_failure_build(
    sbuildlog: &SbuildLog,
    failed_stage: &str,
) -> Result<Option<SbuildFailure>, Error> {
    let phase = Phase::Build;
    let (section, r#match, error) = if let Some(section) = sbuildlog.get_section(Some("build")) {
        let lines_ref = section.lines();
        let (section_lines, _files) = strip_build_tail(&lines_ref, None);
        let (r#match, error) = Failure::split(find_build_failure_description(section_lines)?);
        (Some(section), r#match, error)
    } else {
        (None, None, None)
    };
    let description = if let Some(error) = error.as_ref() {
        error.to_string()
    } else if let Some(r#match) = r#match.as_ref() {
        r#match.line().trim_end_matches('\n').to_string()
    } else {
        format!("build failed stage {}", failed_stage)
    };
    Ok(Some(SbuildFailure {
        stage: Some(failed_stage.to_string()),
        description: Some(description),
        error,
        phase: Some(phase),
        section: section.cloned(),
        r#match,
    }))
}

/// Analyzes log sections to find failures in the apt-get update stage.
///
/// This function examines the log for errors that occurred during the "apt-get update"
/// stage of an sbuild build process, such as repository access issues.
///
/// # Arguments
/// * `sbuildlog` - The parsed sbuild log to analyze
/// * `failed_stage` - The stage name that failed
///
/// # Returns
/// An optional SbuildFailure structure with information about the failure
pub fn find_failure_apt_get_update(
    sbuildlog: &SbuildLog,
    failed_stage: &str,
) -> Option<SbuildFailure> {
    let SectionFailure {
        section: focus_section,
        failure,
    } = crate::apt::find_apt_get_update_failure(sbuildlog);
    let (r#match, error) = Failure::split(failure);
    let description = if let Some(error) = error.as_ref() {
        error.to_string()
    } else if let Some(r#match) = r#match.as_ref() {
        r#match.line().trim_end_matches('\n').to_string()
    } else {
        format!("build failed stage {}", failed_stage)
    };
    Some(SbuildFailure {
        stage: Some(failed_stage.to_string()),
        description: Some(description),
        error,
        phase: Some(Phase::AptGetUpdate),
        section: sbuildlog.get_section(focus_section).cloned(),
        r#match,
    })
}

/// Searches for architecture check failures in log lines.
///
/// This function examines log lines to identify architecture compatibility issues,
/// such as when a package doesn't support the current architecture.
///
/// # Arguments
/// * `lines` - The log lines to search
///
/// # Returns
/// The failure, if one was found
fn find_arch_check_failure_description(lines: &[&str]) -> Option<Failure> {
    for (offset, line) in lines.enumerate_forward(None) {
        if let Some((_, arch, arch_list)) = lazy_regex::regex_captures!(
            "E: dsc: (.*) not in arch list or does not match any arch wildcards: (.*) -- skipping",
            line
        ) {
            let error = ArchitectureNotInList {
                arch: arch.to_string(),
                arch_list: arch_list
                    .split_whitespace()
                    .map(|x| x.to_string())
                    .collect(),
            };
            return Some(Failure::at_line(
                lines,
                offset,
                "direct regex",
                Some(Box::new(error)),
            ));
        }
    }
    let last = lines.len().checked_sub(1)?;
    Some(Failure::at_line(lines, last, "direct regex", None))
}

/// Analyzes log sections to find failures in the architecture check stage.
///
/// This function examines the log for errors that occurred during the "arch-check"
/// stage of an sbuild build process, such as unsupported architectures.
///
/// # Arguments
/// * `sbuildlog` - The parsed sbuild log to analyze
/// * `failed_stage` - The stage name that failed
///
/// # Returns
/// An optional SbuildFailure structure with information about the failure
pub fn find_failure_arch_check(sbuildlog: &SbuildLog, failed_stage: &str) -> Option<SbuildFailure> {
    let section = sbuildlog.get_section(Some("check architectures"));
    let (r#match, error) =
        Failure::split(section.and_then(|s| find_arch_check_failure_description(&s.lines())));
    let description = if let Some(error) = error.as_ref() {
        error.to_string()
    } else {
        format!("build failed stage {}", failed_stage)
    };
    Some(SbuildFailure {
        stage: Some(failed_stage.to_string()),
        description: Some(description),
        error,
        phase: None,
        section: section.cloned(),
        r#match,
    })
}

/// Analyzes log sections to find failures in the disk space check stage.
///
/// This function examines the log for errors that occurred during the "check-space"
/// stage of an sbuild build process, such as insufficient disk space.
///
/// # Arguments
/// * `sbuildlog` - The parsed sbuild log to analyze
/// * `failed_stage` - The stage name that failed
///
/// # Returns
/// An optional SbuildFailure structure with information about the failure, or
/// an error if the log could not be interpreted
pub fn find_failure_check_space(
    sbuildlog: &SbuildLog,
    failed_stage: &str,
) -> Result<Option<SbuildFailure>, Error> {
    let Some(section) = sbuildlog.get_section(Some("cleanup")) else {
        return Ok(None);
    };
    let (r#match, error) = Failure::split(find_check_space_failure_description(&section.lines())?);
    let description = if let Some(ref error) = error {
        error.to_string()
    } else {
        format!("build failed stage {}", failed_stage)
    };
    Ok(Some(SbuildFailure {
        stage: Some(failed_stage.to_string()),
        description: Some(description),
        error,
        phase: None,
        section: Some(section.clone()),
        r#match,
    }))
}

/// Section title for dose3 dependency resolution logs.
///
/// This is the standard section title used in sbuild logs when using the dose3/aspcud
/// dependency resolver to install build dependencies.
pub const DOSE3_SECTION: &str = "install dose3 build dependencies (aspcud-based resolver)";

/// Section title for dose3 dependency resolution logs from the aptitude resolver.
pub const APTITUDE_DOSE3_SECTION: &str =
    "install dose3 build dependencies (aptitude-based resolver)";

/// Examines sbuild logs for dependency installation failures.
///
/// This function looks for failures during the dependency installation phase,
/// searching in multiple possible dependency installation sections including
/// dose3-based and apt-based dependency resolution.
///
/// # Arguments
/// * `sbuildlog` - The parsed sbuild log to analyze
///
/// # Returns
/// The title of the section that was analyzed, if any, and the failure found in
/// it, or an error if the log could not be interpreted
pub fn find_install_deps_failure_description(
    sbuildlog: &SbuildLog,
) -> Result<SectionFailure<'_>, Error> {
    let dose3_section = [DOSE3_SECTION, APTITUDE_DOSE3_SECTION]
        .into_iter()
        .find_map(|title| Some((title, sbuildlog.get_section_lines(Some(title))?)));
    // Where to point if there is no problem anywhere.
    let mut fallback = SectionFailure {
        section: None,
        failure: None,
    };
    if let Some((dose3_section, dose3_lines)) = dose3_section {
        let dose3 = crate::apt::find_cudf_output(&dose3_lines)?;
        if let Some((dose3_offsets, dose3_output)) = dose3 {
            let error = crate::apt::error_from_dose3_reports(dose3_output.report.as_slice())?;
            // dose3 can find nothing wrong with dependencies that apt can't satisfy.
            let broken = error.is_some();
            let r#match = crate::MultiLineMatch::from_lines(&dose3_lines, dose3_offsets, None);
            fallback = SectionFailure {
                section: Some(dose3_section),
                failure: Some(Failure::new(r#match, error)),
            };
            if broken {
                return Ok(fallback);
            }
        }
    }

    const SECTION: &str = "Install package build dependencies";
    let build_dependencies_lines = sbuildlog.get_section_lines(Some(SECTION));
    if let Some(build_dependencies_lines) = build_dependencies_lines {
        let dose3 = crate::apt::find_cudf_output(&build_dependencies_lines)?;
        if let Some((dose3_offsets, dose3_output)) = dose3 {
            let error = crate::apt::error_from_dose3_reports(dose3_output.report.as_slice())?;
            let r#match =
                crate::MultiLineMatch::from_lines(&build_dependencies_lines, dose3_offsets, None);
            return Ok(SectionFailure {
                section: Some(SECTION),
                failure: Some(Failure::new(r#match, error)),
            });
        }
        let failure = crate::apt::find_apt_get_failure(&build_dependencies_lines);
        if failure.is_some() || fallback.section.is_none() {
            return Ok(SectionFailure {
                section: Some(SECTION),
                failure,
            });
        }
    }

    for section in sbuildlog.sections() {
        if section.title.is_none() {
            continue;
        }
        if lazy_regex::regex_is_match!(
            "install (.*) build dependencies.*",
            &section.title.as_ref().unwrap().to_lowercase()
        ) {
            if let Some(failure) = crate::apt::find_apt_get_failure(&section.lines()) {
                return Ok(SectionFailure {
                    section: section.title.as_deref(),
                    failure: Some(failure),
                });
            }
        }
    }

    Ok(fallback)
}

/// Analyzes log sections to find failures in the dependency installation stage.
///
/// This function examines the log for errors that occurred during the "install-deps"
/// or "explain-bd-uninstallable" stages of an sbuild build process, such as
/// unresolvable dependencies or package conflicts.
///
/// # Arguments
/// * `sbuildlog` - The parsed sbuild log to analyze
/// * `failed_stage` - The stage name that failed
///
/// # Returns
/// An optional SbuildFailure structure with information about the failure, or
/// an error if the log could not be interpreted
pub fn find_failure_install_deps(
    sbuildlog: &SbuildLog,
    failed_stage: &str,
) -> Result<Option<SbuildFailure>, Error> {
    let SectionFailure {
        section: mut focus_section,
        mut failure,
    } = find_install_deps_failure_description(sbuildlog)?;
    // Without the package lists from `apt-get update`, apt cannot install anything.
    if failure.as_ref().and_then(|f| f.problem.as_ref()).is_none() {
        if let Some(fetch_failure) = crate::apt::find_apt_get_update_fetch_warning(sbuildlog) {
            focus_section = Some("update chroot");
            failure = Some(fetch_failure);
        }
    }
    let (r#match, error) = Failure::split(failure);
    let description = if let Some(error) = error.as_ref() {
        error.to_string()
    } else if let Some(r#match) = r#match.as_ref() {
        if let Some(rest) = r#match.line().strip_prefix("E: ") {
            rest.trim_end_matches('\n').to_string()
        } else {
            r#match.line().trim_end_matches('\n').to_string()
        }
    } else {
        format!("build failed stage {}", failed_stage)
    };
    let phase = Phase::Build;
    Ok(Some(SbuildFailure {
        stage: Some(failed_stage.to_string()),
        description: Some(description.to_string()),
        error,
        phase: Some(phase),
        section: sbuildlog.get_section(focus_section).cloned(),
        r#match,
    }))
}

/// Analyzes log sections to find failures in the autopkgtest stage.
///
/// This function examines the log for errors that occurred during the autopkgtest
/// stages of an sbuild build process, including post-build commands and
/// automated test failures.
///
/// # Arguments
/// * `sbuildlog` - The parsed sbuild log to analyze
/// * `failed_stage` - The stage name that failed
///
/// # Returns
/// An optional SbuildFailure structure with information about the failure, or
/// an error if `failed_stage` is not one of "autopkgtest",
/// "run-post-build-commands" or "post-build"
pub fn find_failure_autopkgtest(
    sbuildlog: &SbuildLog,
    failed_stage: &str,
) -> Result<Option<SbuildFailure>, Error> {
    let focus_section = match failed_stage {
        "run-post-build-commands" => "post build commands",
        "post-build" => "post build",
        "autopkgtest" => "autopkgtest",
        _ => {
            return Err(Error::new(format!(
                "unsupported autopkgtest stage: {}",
                failed_stage
            )));
        }
    };
    let section = sbuildlog.get_section(Some(focus_section));
    let (description, error, r#match, phase) = if let Some(section) = section {
        let (failure, testname, description) =
            crate::autopkgtest::find_autopkgtest_failure_description(&section.lines())?
                .map_or((None, None, None), |f| {
                    (Some(f.failure), f.testname, f.description)
                });
        let (r#match, error) = Failure::split(failure);
        let description = description.or_else(|| error.as_ref().map(|x| x.to_string()));
        // testname is None when the testbed dies before any test runs;
        // we're still in the autopkgtest section, so emit the phase
        // anyway so callers don't drop it as MissingPhase.
        let phase = Some(Phase::AutoPkgTest(
            testname.unwrap_or_else(|| "<setup>".to_string()),
        ));
        (description, error, r#match, phase)
    } else {
        (None, None, None, None)
    };
    let description = description.unwrap_or_else(|| format!("build failed stage {}", failed_stage));
    Ok(Some(SbuildFailure {
        stage: Some(failed_stage.to_string()),
        description: Some(description),
        error,
        phase,
        section: section.cloned(),
        r#match,
    }))
}

/// Creates a SbuildFailure by analyzing a complete sbuild log.
///
/// This function analyzes a complete sbuild log and creates a SbuildFailure
/// containing information about what went wrong during the build.
///
/// # Arguments
/// * `sbuildlog` - The parsed sbuild log to analyze
///
/// # Returns
/// A SbuildFailure structure with information about the failure, or an error
/// if a matcher could not interpret the log
pub fn worker_failure_from_sbuild_log(sbuildlog: &SbuildLog) -> Result<SbuildFailure, Error> {
    // TODO(jelmer): Doesn't this do the same thing as the tail?
    if sbuildlog
        .sections()
        .map(|x| x.title.as_deref())
        .collect::<Vec<_>>()
        == vec![None]
    {
        let section = sbuildlog.sections().next().unwrap();
        let (r#match, error) = Failure::split(find_preamble_failure_description(&section.lines())?);
        if let Some(error) = error {
            return Ok(SbuildFailure {
                stage: Some("unpack".to_string()),
                description: Some(error.to_string()),
                error: Some(error),
                section: Some(section.clone()),
                r#match,
                phase: Some(Phase::Unpack),
            });
        }
    }

    let failed_stage = sbuildlog.get_failed_stage()?;

    let overall_failure = match failed_stage.as_deref() {
        None => None,
        Some(failed_stage @ "fetch-src") => find_failure_fetch_src(sbuildlog, failed_stage)?,
        Some(failed_stage @ "create-session") => {
            find_failure_create_session(sbuildlog, failed_stage)
        }
        Some(failed_stage @ "unpack") => find_failure_unpack(sbuildlog, failed_stage)?,
        Some(failed_stage @ "build") => find_failure_build(sbuildlog, failed_stage)?,
        Some(failed_stage @ "apt-get-update") => {
            find_failure_apt_get_update(sbuildlog, failed_stage)
        }
        Some(failed_stage @ "arch-check") => find_failure_arch_check(sbuildlog, failed_stage),
        Some(failed_stage @ "check-space") => find_failure_check_space(sbuildlog, failed_stage)?,
        Some(failed_stage @ ("install-deps" | "explain-bd-uninstallable")) => {
            find_failure_install_deps(sbuildlog, failed_stage)?
        }
        // We run autopkgtest as only post-build step at the moment.
        Some(failed_stage @ ("autopkgtest" | "run-post-build-commands" | "post-build")) => {
            find_failure_autopkgtest(sbuildlog, failed_stage)?
        }
        Some(failed_stage) => {
            log::warn!("unknown failed stage: {}", failed_stage);
            None
        }
    };

    if let Some(overall_failure) = overall_failure {
        return Ok(overall_failure);
    } else if let Some(failed_stage) = failed_stage {
        log::warn!("unknown failed stage: {}", failed_stage);
        let description = format!("build failed stage {}", failed_stage);
        return Ok(SbuildFailure {
            stage: Some(failed_stage),
            description: Some(description),
            error: None,
            phase: None,
            section: None,
            r#match: None,
        });
    }

    let mut description = Some("build failed".to_string());
    let mut r#match = None;
    let mut error = None;
    let mut section = None;
    let phase = Phase::BuildEnv;
    if sbuildlog
        .sections()
        .map(|s| s.title.as_deref())
        .collect::<Vec<_>>()
        == vec![None]
    {
        let s = sbuildlog.sections().next().unwrap();
        (r#match, error) = Failure::split(find_preamble_failure_description(&s.lines())?);
        if let Some(error) = error.as_ref() {
            description = Some(error.to_string());
        } else {
            (r#match, error) = Failure::split(find_build_failure_description(&s.lines())?);
            if let Some(r#match) = r#match.as_ref() {
                description = Some(r#match.line().trim_end_matches('\n').to_string());
            }
            // If we couldn't attach a specific Problem (either no match at
            // all, or a generic fallback like the `ERROR: .*` secondary
            // regex), check for a `brz: ERROR:` line which usually carries
            // a more identifiable cause (uscan failures, missing tarballs,
            // etc.).
            if error.is_none() {
                if let Some((e, d)) = crate::brz::find_brz_build_error(&s.lines())? {
                    if e.is_some() {
                        description = Some(d.to_string());
                        error = e;
                    } else if r#match.is_none() {
                        description = Some(d.to_string());
                    }
                }
            }
        }
        section = Some(s);
    }
    Ok(SbuildFailure {
        stage: failed_stage,
        description,
        error,
        phase: Some(phase),
        section: section.cloned(),
        r#match,
    })
}

/// Searches for disk space check failures in log lines.
///
/// This function examines log lines to identify disk space issues,
/// such as insufficient space for the build process.
///
/// # Arguments
/// * `lines` - The log lines to search
///
/// # Returns
/// The failure, if one was found
fn find_check_space_failure_description(lines: &[&str]) -> Result<Option<Failure>, Error> {
    for (offset, line) in lines.enumerate_forward(None) {
        if line == "E: Disk space is probably not sufficient for building.\n" {
            let sizes = lines.get(offset + 1).and_then(|next| {
                lazy_regex::regex_captures!(
                    "I: Source needs ([0-9]+) KiB, while ([0-9]+) KiB is free.\n",
                    next
                )
            });
            if let Some((_, needed, free)) = sizes {
                return Ok(Some(Failure::at_line(
                    lines,
                    offset,
                    "direct regex",
                    Some(Box::new(InsufficientDiskSpace {
                        needed: needed.parse()?,
                        free: free.parse()?,
                    }) as Box<dyn Problem>),
                )));
            }
            return Ok(Some(Failure::at_line(lines, offset, "direct match", None)));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_sbuild_log() {
        let log = include_str!("testdata/sbuild.0.log");
        let sbuild_log: SbuildLog = log.parse().unwrap();
        assert_eq!(
            sbuild_log.section_titles(),
            vec![
                "Update chroot",
                "Fetch source files",
                "Check architectures",
                "Build environment",
                "Cleanup",
                "Summary"
            ]
        );
        assert_eq!(sbuild_log.get_failed_stage().unwrap(), None);
        assert_eq!(
            sbuild_log.summary().unwrap().unwrap(),
            Summary {
                version: Some("0.1.3-1".parse().unwrap()),
                fail_stage: None,
                autopkgtest: Some("pass".to_string()),
                build_architecture: Some("amd64".to_string()),
                build_type: Some("binary".to_string()),
                build_space: Some(Space::Bytes(41428)),
                build_time: Some(Duration::from_secs(3)),
                distribution: Some("unstable".to_string()),
                host_architecture: Some("amd64".to_string()),
                install_time: Some(Duration::from_secs(4)),
                job: Some(
                    "/home/jelmer/src/debcargo-conf/build/rust-always-assert_0.1.3-1.dsc"
                        .to_string()
                ),
                lintian: Some("warn".to_string()),
                machine_architecture: Some("amd64".to_string()),
                package: Some("rust-always-assert".to_string()),
                package_time: Some(Duration::from_secs(72)),
                source_version: Some("0.1.3-1".parse().unwrap()),
                space: Some(Space::Bytes(41428)),
                status: Some("successful".to_string()),
            }
        );
    }

    #[test]
    fn test_strip_build_tail() {
        assert_eq!(
            strip_build_tail(
                &[
                    "Build finished at 2023-09-16T16:47:58Z",
                    "--------------------------------------------------------------------------------",
                    "Finished at 2023-09-16T16:47:58Z",
                    "Build needed 00:01:12, 41428k disk space",
                ],
                None
            ),
            (
                &[
                ][..],
                HashMap::new()
            )
        );
        let meson_log_lines = r#"Build started at 2022-07-21T04:21:47.088879
Main binary: /usr/bin/python3
Build Options: -Dprefix=/usr -Dlibdir=lib/x86_64-linux-gnu -Dlocalstatedir=/var -Dsysconfdir=/etc -Dbuildtype=plain -Dwrap_mode=nodownload
Python system: Linux
The Meson build system
Version: 0.56.2
Source dir: /<<PKGBUILDDIR>>
Build dir: /<<PKGBUILDDIR>>/obj-x86_64-linux-gnu
Build type: native build

../meson.build:1:0: ERROR: Meson version is 0.56.2 but project requires >= 0.57.0
dh_auto_configure: error: cd obj-x86_64-linux-gnu && LC_ALL=C.UTF-8 meson .. --wrap-mode=nodownload --buildtype=plain --prefix=/usr --sysconfdir=/etc --localstatedir=/var --libdir=lib/x86_64-linux-gnu returned exit code 1
make: *** [debian/rules:13: binary] Error 25
dpkg-buildpackage: error: debian/rules binary subprocess returned exit status 2
"#.lines().collect::<Vec<_>>();
        assert_eq!(
            strip_build_tail(
                include_str!("testdata/sbuild.meson.log")
                    .lines()
                    .collect::<Vec<_>>()
                    .as_slice(),
                None
            ),
            (
                r#" --sysconfdir=/etc --localstatedir=/var --libdir=lib/x86_64-linux-gnu
The Meson build system
Version: 0.56.2
Source dir: /<<PKGBUILDDIR>>
Build dir: /<<PKGBUILDDIR>>/obj-x86_64-linux-gnu
Build type: native build

../meson.build:1:0: ERROR: Meson version is 0.56.2 but project requires >= 0.57.0

A full log can be found at /<<PKGBUILDDIR>>/obj-x86_64-linux-gnu/meson-logs/meson-log.txt
cd obj-x86_64-linux-gnu && tail -v -n \+0 meson-logs/meson-log.txt
"#
                .lines()
                .collect::<Vec<_>>()
                .as_slice(),
                maplit::hashmap! {
                        "meson-logs/meson-log.txt" => meson_log_lines.as_slice(),
                }
            )
        );
    }

    #[test]
    fn test_find_failed_stage() {
        let lines = &["Foo: bar", "Fail-Stage: unpack", "Bar: baz"];
        assert_eq!(find_failed_stage(lines), Some("unpack"));

        let lines = &["Foo: bar", "Bar: baz"];
        assert_eq!(find_failed_stage(lines), None);
    }

    #[test]
    fn test_parse_summary() {
        let summary_lines = &[
            "Package: rust-always-assert",
            "Version: 0.1.3-1",
            "Distribution: unstable",
            "Status: successful",
            "Build-Time: 3",
            "--------------------------------------------------------------------------------",
            "Finished at 2026-11-13T09:21:15Z",
            "Build needed 00:00:19, 31428k disk space",
        ];
        let summary = parse_summary(summary_lines).unwrap();
        assert_eq!(summary.package, Some("rust-always-assert".to_string()));
        assert_eq!(summary.version, Some("0.1.3-1".parse().unwrap()));
        assert_eq!(summary.distribution, Some("unstable".to_string()));
        assert_eq!(summary.status, Some("successful".to_string()));
        assert_eq!(summary.build_time, Some(Duration::from_secs(3)));
    }

    #[test]
    fn test_parse_summary_invalid_value() {
        let err = parse_summary(&["Package: foo", "Build-Time: 3s"]).unwrap_err();
        assert_eq!(
            err.to_string(),
            "invalid Build-Time in summary: \"3s\" at line 2"
        );
        assert_eq!(
            std::error::Error::source(&err).unwrap().to_string(),
            "invalid digit found in string"
        );

        let err = parse_summary(&["Version: 1.0 1"]).unwrap_err();
        assert_eq!(
            err.to_string(),
            "invalid Version in summary: \"1.0 1\" at line 1"
        );
    }

    #[test]
    fn test_worker_failure_invalid_summary() {
        let sep = format!("+{}+", "-".repeat(78));
        let log: SbuildLog = format!("{sep}\n| Summary |\n{sep}\n\nSpace: lots\n")
            .parse()
            .unwrap();
        let err = worker_failure_from_sbuild_log(&log).err().unwrap();
        assert_eq!(
            err.to_string(),
            "invalid Space in summary: \"lots\" at line 2"
        );
    }

    #[test]
    fn test_find_failure_install_deps_aptitude() {
        let sep = format!("+{}+", "-".repeat(78));
        let log: SbuildLog = format!(
            "{sep}
| Install package build dependencies |
{sep}

Merged Build-Depends: debhelper-compat (= 13), python-all, build-essential
{sep}
| Install dose3 build dependencies (aptitude-based resolver) |
{sep}

output-version: 1.2
native-architecture: amd64
report:
 -
  package: sbuild-build-depends-main-dummy
  version: 0.invalid.0
  architecture: amd64
  status: broken
  reasons:
   -
    missing:
     pkg:
      package: sbuild-build-depends-main-dummy
      version: 0.invalid.0
      architecture: amd64
      unsat-dependency: python-all:amd64
background-packages: 77060
{sep}
| Summary |
{sep}

Fail-Stage: install-deps
"
        )
        .parse()
        .unwrap();
        let failure = worker_failure_from_sbuild_log(&log).unwrap();
        assert_eq!(failure.stage.as_deref(), Some("install-deps"));
        assert_eq!(
            failure.error.as_deref(),
            Some(&UnsatisfiedAptDependencies {
                relations: "python-all:amd64".to_owned()
            } as &dyn Problem)
        );
        assert_eq!(
            failure.section.unwrap().title.as_deref(),
            Some("Install dose3 build dependencies (aptitude-based resolver)")
        );
    }

    #[test]
    fn test_find_failure_install_deps_dose3_nothing_broken() {
        let sep = format!("+{}+", "-".repeat(78));
        let log: SbuildLog = format!(
            "{sep}
| Install package build dependencies |
{sep}

Setup apt archive
{sep}
| Install main build dependencies (aspcud-based resolver) |
{sep}

The following packages have unmet dependencies:
 sbuild-build-depends-main-dummy : Depends: debhelper-compat (= 13)
                                   Depends: cargo but it is not going to be installed
                                   Depends: libfoo-dev (>= 1.0) but it is not installable
                                   Depends: libbar-dev but it is not installable
W: Encountered an unexpected section with 1 fields: Message: (UNSAT) No Solutions
E: Broken packages
apt-get failed.
Package installation failed
{sep}
| Install dose3 build dependencies (aspcud-based resolver) |
{sep}

output-version: 1.2
native-architecture: amd64
report:
 -
  package: sbuild-build-depends-main-dummy
  version: 0.invalid.0
  architecture: amd64
  status: ok
background-packages: 78498
{sep}
| Summary |
{sep}

Fail-Stage: install-deps
"
        )
        .parse()
        .unwrap();
        let failure = worker_failure_from_sbuild_log(&log).unwrap();
        assert_eq!(
            failure.description.as_deref(),
            Some("unsatisfied apt dependencies: libfoo-dev (>= 1.0), libbar-dev")
        );
        assert_eq!(
            failure.section.unwrap().title.as_deref(),
            Some("Install main build dependencies (aspcud-based resolver)")
        );
        assert_eq!(failure.r#match.unwrap().offsets(), vec![4, 5]);
    }

    #[test]
    fn test_find_failure_install_deps_apt() {
        let sep = format!("+{}+", "-".repeat(78));
        let log: SbuildLog = format!(
            "{sep}
| Update chroot |
{sep}

Err:1 http://deb.debian.org/debian unstable InRelease
  Could not resolve 'apt-cache.invalid'
W: Failed to fetch http://deb.debian.org/debian/dists/unstable/InRelease  Could not resolve 'apt-cache.invalid'
W: Some index files failed to download. They have been ignored, or old ones used instead.
{sep}
| Install package build dependencies |
{sep}

The following packages have unmet dependencies:
 sbuild-build-depends-main-dummy : Depends: debhelper-compat (= 13) but it is not installable
E: Unable to satisfy dependencies. Reached two conflicting assignments:
apt-get failed.
E: Package installation failed
E: Failed to explain bd-uninstallable
{sep}
| Summary |
{sep}

Fail-Stage: explain-bd-uninstallable
"
        )
        .parse()
        .unwrap();
        let failure = worker_failure_from_sbuild_log(&log).unwrap();
        assert_eq!(failure.stage.as_deref(), Some("explain-bd-uninstallable"));
        assert_eq!(
            failure.error.as_deref(),
            Some(&AptFetchFailure {
                url: Some("http://deb.debian.org/debian/dists/unstable/InRelease".to_owned()),
                error: "Could not resolve 'apt-cache.invalid'".to_owned(),
            } as &dyn Problem)
        );
        assert_eq!(
            failure.section.unwrap().title.as_deref(),
            Some("Update chroot")
        );
    }

    #[test]
    fn test_space_from_str() {
        let space: Space = "1024".parse().unwrap();
        assert_eq!(space, Space::Bytes(1024));

        let space: Space = "n/a".parse().unwrap();
        assert_eq!(space, Space::NotAvailable);
    }

    #[test]
    fn test_parse_sbuild_log_first_section_offsets() {
        let sep = format!("+{}+", "-".repeat(78));
        let log = format!("start\n{sep}\n| Build |\n{sep}\nbuilding\n");
        let offsets: Vec<_> = parse_sbuild_log(log.as_bytes())
            .unwrap()
            .map(|s| (s.title, s.offsets))
            .collect();
        assert_eq!(
            offsets,
            vec![(None, (0, 1)), (Some("Build".to_string()), (4, 5))]
        );

        let log: SbuildLog = "start\n/bin/sh: 1: cmake: not found\n".parse().unwrap();
        let failure = worker_failure_from_sbuild_log(&log).unwrap();
        assert_eq!(
            failure.error.as_deref(),
            Some(&crate::problems::common::MissingCommand {
                command: "cmake".to_owned()
            } as &dyn Problem)
        );
        let lineno = failure.section.unwrap().offsets.0 + failure.r#match.unwrap().lineno();
        assert_eq!(lineno, 2);
    }

    struct FailingReader;

    impl std::io::Read for FailingReader {
        fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("read failed"))
        }
    }

    #[test]
    fn test_parse_sbuild_log_read_error() {
        let reader = BufReader::new(std::io::Read::chain(&b"foo\n"[..], FailingReader));
        let err = SbuildLog::try_from(reader).unwrap_err();
        assert_eq!(err.to_string(), "read failed");
    }

    #[test]
    fn test_parse_sbuild_log_read_error_after_separator() {
        let sep = format!("+{}+\n", "-".repeat(78));
        let reader = BufReader::new(std::io::Read::chain(sep.as_bytes(), FailingReader));
        let err = SbuildLog::try_from(reader).unwrap_err();
        assert_eq!(err.to_string(), "read failed");
    }

    #[test]
    fn test_sbuild_log_get_section() {
        let sections = vec![
            SbuildLogSection {
                title: Some("Section1".to_string()),
                offsets: (1, 5),
                lines: vec!["Line1".to_string(), "Line2".to_string()],
            },
            SbuildLogSection {
                title: Some("Section2".to_string()),
                offsets: (6, 10),
                lines: vec!["Line3".to_string(), "Line4".to_string()],
            },
        ];
        let log = SbuildLog(sections);

        let section = log.get_section(Some("Section1"));
        assert!(section.is_some());
        assert_eq!(section.unwrap().lines, vec!["Line1", "Line2"]);

        let section = log.get_section(Some("NonExistent"));
        assert!(section.is_none());
    }

    /// Regression for the timestamp suffix sbuild adds to most
    /// section headers (`| Build      Wed, 29 Apr 2026 15:17:54
    /// +0000 |`). Without stripping it, the parsed title is the
    /// whole padded string and lookups by name miss every section
    /// after the first — the in-tree fixture is from an older
    /// sbuild that emits bare titles, which masked the issue.
    #[test]
    fn test_strip_section_header_timestamp() {
        // Real sbuild header forms.
        assert_eq!(
            strip_section_header_timestamp(
                "Build                                      Wed, 29 Apr 2026 15:17:54 +0000"
            ),
            "Build"
        );
        assert_eq!(
            strip_section_header_timestamp(
                "Update chroot                                Wed,  3 Jan 2024 09:01:02 -0800"
            ),
            "Update chroot"
        );
        // Old-style header without a timestamp passes through.
        assert_eq!(strip_section_header_timestamp("Build"), "Build");
        assert_eq!(
            strip_section_header_timestamp("Build environment"),
            "Build environment"
        );
        // Anchored match: a timestamp earlier in the string isn't
        // a suffix and must NOT be stripped.
        assert_eq!(
            strip_section_header_timestamp("Note Wed, 29 Apr 2026 15:17:54 +0000 was today"),
            "Note Wed, 29 Apr 2026 15:17:54 +0000 was today"
        );
    }

    /// Regression for the case-mismatch between title-case section
    /// headers (sbuild emits `"Build"`, `"Cleanup"`, etc.) and the
    /// lowercase tags `find_failure_*` calls `get_section` with.
    /// Pre-fix every per-stage failure lookup silently returned
    /// `None`, so `worker_failure_from_sbuild_log` came back with
    /// `section: None` / `match: None` on actually-failing builds.
    #[test]
    fn test_sbuild_log_get_section_is_case_insensitive() {
        let sections = vec![
            SbuildLogSection {
                title: Some("Build".to_string()),
                offsets: (1, 5),
                lines: vec!["dpkg-buildpackage: error: …".to_string()],
            },
            SbuildLogSection {
                title: Some("Fetch source files".to_string()),
                offsets: (6, 10),
                lines: vec!["fetched".to_string()],
            },
        ];
        let log = SbuildLog(sections);

        // Lowercase lookup against title-case section header
        // returns the actual title-case section, not a synthesized one.
        assert_eq!(
            log.get_section(Some("build"))
                .and_then(|s| s.title.as_deref()),
            Some("Build")
        );
        assert_eq!(
            log.get_section(Some("BUILD"))
                .and_then(|s| s.title.as_deref()),
            Some("Build")
        );
        assert_eq!(
            log.get_section(Some("fetch source files"))
                .and_then(|s| s.title.as_deref()),
            Some("Fetch source files")
        );
        // Exact-case still matches (we didn't break the fast path).
        assert_eq!(
            log.get_section(Some("Build"))
                .and_then(|s| s.title.as_deref()),
            Some("Build")
        );
        // Mismatched name still misses.
        assert!(log.get_section(Some("install-deps")).is_none());
    }

    /// `get_section_lines` is the convenience wrapper most callers
    /// (e.g. `find_failure_fetch_src`) reach for; it must inherit the
    /// same case-insensitive matching as `get_section`.
    #[test]
    fn test_sbuild_log_get_section_lines_is_case_insensitive() {
        let sections = vec![SbuildLogSection {
            title: Some("Cleanup".to_string()),
            offsets: (1, 3),
            lines: vec!["line1".to_string(), "line2".to_string()],
        }];
        let log = SbuildLog(sections);

        assert_eq!(
            log.get_section_lines(Some("cleanup")),
            Some(vec!["line1", "line2"])
        );
        assert_eq!(
            log.get_section_lines(Some("CLEANUP")),
            Some(vec!["line1", "line2"])
        );
        assert_eq!(log.get_section_lines(Some("nope")), None);
    }

    /// `get_section(None)` matches the unnamed (preamble) section,
    /// independently of any title-bearing sections in the log. The
    /// post-fix `match title { None => …, Some(_) => … }` arm is
    /// what guarantees this; a naive `eq_ignore_ascii_case` over
    /// `Option<&str>` would not.
    #[test]
    fn test_sbuild_log_get_section_none_matches_unnamed_section() {
        let sections = vec![
            SbuildLogSection {
                title: None,
                offsets: (1, 2),
                lines: vec!["preamble".to_string()],
            },
            SbuildLogSection {
                title: Some("Build".to_string()),
                offsets: (3, 4),
                lines: vec!["building".to_string()],
            },
        ];
        let log = SbuildLog(sections);

        let preamble = log.get_section(None).expect("unnamed section");
        assert_eq!(preamble.title, None);
        assert_eq!(preamble.lines, vec!["preamble".to_string()]);

        // A `Some(_)` lookup must not match an unnamed section.
        let only_unnamed = SbuildLog(vec![SbuildLogSection {
            title: None,
            offsets: (1, 1),
            lines: vec!["x".to_string()],
        }]);
        assert!(only_unnamed.get_section(Some("anything")).is_none());
    }

    /// When several sections share a (case-insensitive) title — sbuild
    /// occasionally emits the same banner twice on retry — the lookup
    /// must keep returning the *first* match, matching the pre-fix
    /// "first hit wins" semantics of the old `==` comparison.
    #[test]
    fn test_sbuild_log_get_section_returns_first_match() {
        let sections = vec![
            SbuildLogSection {
                title: Some("Build".to_string()),
                offsets: (1, 5),
                lines: vec!["first".to_string()],
            },
            SbuildLogSection {
                title: Some("BUILD".to_string()),
                offsets: (6, 10),
                lines: vec!["second".to_string()],
            },
        ];
        let log = SbuildLog(sections);

        let hit = log.get_section(Some("build")).expect("a match");
        assert_eq!(hit.lines, vec!["first".to_string()]);
        assert_eq!(hit.offsets, (1, 5));
    }

    /// Documents the ASCII-only boundary of `eq_ignore_ascii_case`:
    /// non-ASCII bytes are compared exactly. Real sbuild headers are
    /// ASCII so this is fine in practice — the test exists so a future
    /// change to Unicode case-folding doesn't happen by accident.
    #[test]
    fn test_sbuild_log_get_section_only_folds_ascii() {
        let sections = vec![SbuildLogSection {
            title: Some("Café".to_string()),
            offsets: (1, 1),
            lines: vec![],
        }];
        let log = SbuildLog(sections);

        // ASCII letters around the non-ASCII byte still fold.
        assert!(log.get_section(Some("café")).is_some());
        assert!(log.get_section(Some("CAFé")).is_some());
        // The non-ASCII byte itself is not folded — a different
        // Unicode case form does not match.
        assert!(log.get_section(Some("cafÉ")).is_none());
    }

    #[test]
    fn test_sbuild_log_get_section_lines() {
        let sections = vec![SbuildLogSection {
            title: Some("Section1".to_string()),
            offsets: (1, 5),
            lines: vec!["Line1".to_string(), "Line2".to_string()],
        }];
        let log = SbuildLog(sections);

        let lines = log.get_section_lines(Some("Section1"));
        assert!(lines.is_some());
        assert_eq!(lines.unwrap(), vec!["Line1", "Line2"]);
    }

    #[test]
    fn test_sbuild_log_section_titles() {
        let sections = vec![
            SbuildLogSection {
                title: Some("Section1".to_string()),
                offsets: (1, 5),
                lines: vec![],
            },
            SbuildLogSection {
                title: Some("Section2".to_string()),
                offsets: (6, 10),
                lines: vec![],
            },
        ];
        let log = SbuildLog(sections);

        assert_eq!(log.section_titles(), vec!["Section1", "Section2"]);
    }

    #[test]
    fn test_sbuild_log_sections() {
        let sections = vec![
            SbuildLogSection {
                title: Some("Section1".to_string()),
                offsets: (1, 5),
                lines: vec![],
            },
            SbuildLogSection {
                title: Some("Section2".to_string()),
                offsets: (6, 10),
                lines: vec![],
            },
        ];
        let log = SbuildLog(sections.clone());

        let sections_iter: Vec<_> = log.sections().collect();
        assert_eq!(sections_iter.len(), 2);
        assert_eq!(sections_iter[0].title, Some("Section1".to_string()));
        assert_eq!(sections_iter[1].title, Some("Section2".to_string()));
    }

    #[test]
    fn test_sbuild_log_from_str() {
        let log_content = r#"+------------------------------------------------------------------------------+
|                                                                              |
+------------------------------------------------------------------------------+

+------------------------------------------------------------------------------+
| Section1                                                                      |
+------------------------------------------------------------------------------+
Line1
Line2

+------------------------------------------------------------------------------+
| Section2                                                                      |
+------------------------------------------------------------------------------+
Line3
Line4
"#;

        let log: SbuildLog = log_content.parse().unwrap();
        assert_eq!(log.section_titles(), vec!["Section1", "Section2"]);

        let section1 = log.get_section(Some("Section1")).unwrap();
        assert_eq!(section1.lines(), vec!["Line1\n", "Line2\n"]);

        let section2 = log.get_section(Some("Section2")).unwrap();
        assert_eq!(section2.lines(), vec!["Line3\n", "Line4\n"]);
    }

    #[test]
    fn test_arch_check_failure_description_empty() {
        assert!(find_arch_check_failure_description(&[]).is_none());
    }

    /// Regression: an unpack-stage failure with a recognised preamble error
    /// (here `dpkg-source: error: aborting due to unexpected upstream changes`)
    /// must surface `Phase::Unpack`. Previously it left `phase: None`, which
    /// downstream tooling reports as "missing-phase".
    #[test]
    fn test_find_failure_unpack_sets_phase() {
        let lines = vec![
            "dpkg-source: info: local changes detected, the modified files are:".to_string(),
            " setup.cfg".to_string(),
            "dpkg-source: error: aborting due to unexpected upstream changes, see /tmp/foo.diff"
                .to_string(),
            "E: Failed to package source directory /build/area/foo-1.0".to_string(),
        ];
        let section = SbuildLogSection {
            title: Some("build".to_string()),
            offsets: (1, lines.len()),
            lines,
        };
        let log = SbuildLog(vec![section]);
        let failure = find_failure_unpack(&log, "unpack")
            .unwrap()
            .expect("failure surfaced");
        assert_eq!(failure.phase, Some(Phase::Unpack));
        assert_eq!(failure.stage.as_deref(), Some("unpack"));
        assert!(failure.error.is_some(), "preamble error attached");

        let section = SbuildLogSection {
            title: None,
            offsets: (1, 1),
            lines: vec!["dpkg-source: error: cannot parse Build-Depends field".to_string()],
        };
        let failure = worker_failure_from_sbuild_log(&SbuildLog(vec![section])).unwrap();
        assert_eq!(failure.phase, Some(Phase::Unpack));
    }

    /// Even when `find_failure_unpack` cannot pin down a specific preamble
    /// error, the phase must still be set so the failure is not classified
    /// as missing-phase.
    #[test]
    fn test_find_failure_unpack_sets_phase_without_preamble_match() {
        let section = SbuildLogSection {
            title: Some("build".to_string()),
            offsets: (1, 1),
            lines: vec!["something inscrutable went wrong".to_string()],
        };
        let log = SbuildLog(vec![section]);
        let failure = find_failure_unpack(&log, "unpack")
            .unwrap()
            .expect("failure surfaced");
        assert_eq!(failure.phase, Some(Phase::Unpack));
        assert!(failure.error.is_none());
    }

    #[test]
    fn test_find_failure_fetch_src_empty_section() {
        let sep = format!("+{}+", "-".repeat(78));
        let log: SbuildLog = format!("{sep}\n| Fetch source files |\n{sep}\n")
            .parse()
            .unwrap();
        let failure = find_failure_fetch_src(&log, "fetch-src")
            .unwrap()
            .expect("failure surfaced");
        assert_eq!(failure.stage.as_deref(), Some("fetch-src"));
        assert_eq!(
            failure.description.as_deref(),
            Some("build failed stage fetch-src")
        );
        assert!(failure.error.is_none());
        assert!(failure.r#match.is_none());
    }

    /// Parallel regression for `apt-get update` failures: the phase must
    /// be `AptGetUpdate` rather than `None`.
    #[test]
    fn test_find_failure_apt_get_update_sets_phase() {
        let section = SbuildLogSection {
            title: Some("update chroot".to_string()),
            offsets: (1, 1),
            lines: vec!["E: Failed to fetch http://deb.debian.org/debian/dists/sid/InRelease  Connection failed".to_string()],
        };
        let log = SbuildLog(vec![section]);
        let failure =
            find_failure_apt_get_update(&log, "apt-get-update").expect("failure surfaced");
        assert_eq!(failure.phase, Some(Phase::AptGetUpdate));
    }

    /// Regression: an autopkgtest section that fails before any
    /// individual test runs (e.g. testbed setup error like `eof from
    /// the virtualisation server`) must still get a phase. Returning
    /// `phase=None` here let downstream consumers (ognibuild's
    /// `iterate_with_build_fixers`) collapse the failure to
    /// `MissingPhase` and discard the recognised problem +
    /// description.
    #[test]
    fn test_find_failure_autopkgtest_sets_phase_without_testname() {
        let section = SbuildLogSection {
            title: Some("post build".to_string()),
            offsets: (1, 2),
            lines: vec![
                "autopkgtest [01:50:23]: starting date and time: 2026-05-06 01:50:23+0000".to_string(),
                "autopkgtest [01:50:23]: ERROR: testbed failure: eof from the virtualisation server".to_string(),
            ],
        };
        let log = SbuildLog(vec![section]);
        let failure = find_failure_autopkgtest(&log, "post-build")
            .unwrap()
            .expect("failure surfaced");
        match failure.phase.as_ref().expect("phase must not be None") {
            Phase::AutoPkgTest(name) => {
                assert!(
                    !name.is_empty(),
                    "phase name must be a non-empty sentinel; got {:?}",
                    name
                );
            }
            other => panic!("expected Phase::AutoPkgTest, got {:?}", other),
        }
        assert!(
            failure.error.is_some(),
            "AutopkgtestTestbedFailure problem must survive into the SbuildFailure"
        );
        let desc = failure.description.as_deref().unwrap_or_default();
        assert!(
            desc.contains("eof from the virtualisation server"),
            "description must surface the testbed failure reason; got {:?}",
            desc
        );
    }

    /// When a test was running before the section ended, the phase
    /// must carry that test name (existing behaviour — pin it so the
    /// `<setup>` fallback above doesn't accidentally overwrite a real
    /// testname).
    #[test]
    fn test_find_failure_autopkgtest_keeps_testname_when_present() {
        let section = SbuildLogSection {
            title: Some("autopkgtest".to_string()),
            offsets: (1, 3),
            lines: vec![
                "autopkgtest [10:00:00]: test command1: preparing testbed".to_string(),
                "autopkgtest [10:00:01]: test command1: [-----------------------".to_string(),
                "autopkgtest [10:00:02]: ERROR: testbed failure: eof from the virtualisation server".to_string(),
            ],
        };
        let log = SbuildLog(vec![section]);
        let failure = find_failure_autopkgtest(&log, "autopkgtest")
            .unwrap()
            .expect("failure surfaced");
        match failure.phase.as_ref().expect("phase must be set") {
            Phase::AutoPkgTest(name) => assert_eq!(name, "command1"),
            other => panic!("expected Phase::AutoPkgTest(command1), got {:?}", other),
        }
    }

    #[test]
    fn test_find_failure_autopkgtest_unsupported_stage() {
        let log = SbuildLog(vec![]);
        let err = find_failure_autopkgtest(&log, "build").err().unwrap();
        assert_eq!(err.to_string(), "unsupported autopkgtest stage: build");
    }

    #[test]
    fn test_worker_failure_falls_back_to_brz_parser_after_generic_match() {
        let lines = vec![
            "Building using working tree".to_string(),
            "Building package in normal mode".to_string(),
            "Looking for upstream tarball in local branch.".to_string(),
            "Using uscan to look for the upstream tarball.".to_string(),
            "uscan warn: In debian/watch no matching files for version 1.2.0 in watch line"
                .to_string(),
            "brz: ERROR: UScan failed to run: In debian/watch no matching files for version 1.2.0 in watch line."
                .to_string(),
        ];
        let section = SbuildLogSection {
            title: None,
            offsets: (1, lines.len()),
            lines,
        };
        let log = SbuildLog(vec![section]);
        let failure = worker_failure_from_sbuild_log(&log).unwrap();
        let error = failure
            .error
            .expect("brz parser should attach a Problem on the fallback path");
        assert_eq!(error.kind(), "uscan-request-version-missing");
    }

    #[test]
    fn test_worker_failure_propagates_match_error() {
        let lines = vec![
            "E: Build killed with signal TERM after 99999999999999999999 minutes of inactivity"
                .to_string(),
        ];
        let section = SbuildLogSection {
            title: None,
            offsets: (1, lines.len()),
            lines,
        };
        let log = SbuildLog(vec![section]);
        let Err(error) = worker_failure_from_sbuild_log(&log) else {
            panic!("expected an error");
        };
        assert_eq!(error.message(), "invalid integer");
        assert_eq!(error.offset(), Some(0));
    }

    #[test]
    fn test_serialize_failure_with_section_without_match() {
        let section = SbuildLogSection {
            title: Some("build".to_string()),
            offsets: (1, 1),
            lines: vec!["something inscrutable went wrong".to_string()],
        };
        let log = SbuildLog(vec![section]);
        let failure = find_failure_unpack(&log, "unpack")
            .unwrap()
            .expect("failure surfaced");
        assert_eq!(
            serde_json::to_value(&failure).unwrap(),
            serde_json::json!({
                "stage": "unpack",
                "phase": "unpack",
                "section": "build",
                "origin": null,
                "lineno": null,
            })
        );
    }

    /// `Phase::Unpack` and `Phase::AptGetUpdate` round-trip through serde
    /// with the kebab-case wire names downstream consumers expect.
    #[test]
    fn test_phase_unpack_and_apt_get_update_serde() {
        assert_eq!(
            serde_json::to_string(&Phase::Unpack).unwrap(),
            r#""unpack""#
        );
        assert_eq!(
            serde_json::to_string(&Phase::AptGetUpdate).unwrap(),
            r#""apt-get-update""#
        );
        assert_eq!(
            serde_json::from_str::<Phase>(r#""unpack""#).unwrap(),
            Phase::Unpack
        );
        assert_eq!(
            serde_json::from_str::<Phase>(r#""apt-get-update""#).unwrap(),
            Phase::AptGetUpdate
        );
    }

    #[test]
    fn test_find_preamble_failure_quilt_patch_does_not_apply() {
        let lines = vec![
            "Applying patch debian/patches/foo.patch\n",
            "patching file src/foo.c\n",
            "Hunk #1 FAILED at 10.\n",
            "1 out of 1 hunk FAILED -- rejects in file src/foo.c\n",
            "Patch debian/patches/foo.patch does not apply (enforce with -f)\n",
        ];
        let (m, error) = Failure::split(find_preamble_failure_description(&lines).unwrap());
        let m = m.expect("match");
        assert_eq!(m.lineno(), 5);
        let error = error.expect("problem");
        assert_eq!(error.kind(), "patch-application-failed");
        assert_eq!(error.json(), serde_json::json!({"patchname": "foo.patch"}));
    }

    #[test]
    fn test_find_preamble_failure_dpkg_source_patch() {
        let lines = vec![
            "dpkg-source: error: LC_ALL=C patch -t -F 0 -N -p1 -u -V never -E -b -B .pc/foo.patch/ --reject-file=- < /build/foo-1.0/debian/patches/foo.patch subprocess failed with exit status 1\n",
            "E: Failed to package source directory /build/foo-1.0\n",
        ];
        let (m, error) = Failure::split(find_preamble_failure_description(&lines).unwrap());
        assert_eq!(m.expect("match").lineno(), 1);
        let error = error.expect("problem");
        assert_eq!(error.kind(), "patch-application-failed");
        assert_eq!(error.json(), serde_json::json!({"patchname": "foo.patch"}));

        let lines = vec![
            "dpkg-source: info: if patch 'foo.patch' is correctly applied by quilt, use 'quilt refresh' to update it\n",
            "Died at /usr/share/perl5/Dpkg/Source/Quilt.pm line 214.\n",
            "E: Failed to package source directory /build/foo-1.0\n",
        ];
        let (m, error) = Failure::split(find_preamble_failure_description(&lines).unwrap());
        assert_eq!(m.expect("match").lineno(), 1);
        let error = error.expect("problem");
        assert_eq!(error.json(), serde_json::json!({"patchname": "foo.patch"}));
    }

    #[test]
    fn test_find_preamble_failure_cannot_read_without_slash() {
        let lines = vec!["dpkg-source: error: cannot read foo.patch: No such file or directory\n"];
        let (m, error) = Failure::split(find_preamble_failure_description(&lines).unwrap());
        assert_eq!(m.expect("match").lineno(), 1);
        let error = error.expect("problem");
        assert_eq!(error.kind(), "patch-file-missing");
        assert_eq!(error.json(), serde_json::json!({"path": "foo.patch"}));
    }

    #[test]
    fn test_find_preamble_failure_quilt_patch_without_directory() {
        let lines = vec![
            "Applying patch foo.patch\n",
            "patching file src/foo.c\n",
            "Hunk #1 FAILED at 10.\n",
            "1 out of 1 hunk FAILED -- rejects in file src/foo.c\n",
            "Patch foo.patch does not apply (enforce with -f)\n",
        ];
        let (_, error) = Failure::split(find_preamble_failure_description(&lines).unwrap());
        let error = error.expect("problem");
        assert_eq!(error.kind(), "patch-application-failed");
        assert_eq!(error.json(), serde_json::json!({"patchname": "foo.patch"}));
    }

    #[test]
    fn test_check_space_failure_description_overflow() {
        let lines = [
            "E: Disk space is probably not sufficient for building.\n",
            "I: Source needs 99999999999999999999 KiB, while 500 KiB is free.\n",
        ];
        let err = find_check_space_failure_description(&lines).unwrap_err();
        assert_eq!(
            std::error::Error::source(&err).unwrap().to_string(),
            "number too large to fit in target type"
        );
    }

    #[test]
    fn test_check_space_failure_description_last_line() {
        let lines = ["E: Disk space is probably not sufficient for building.\n"];
        let (m, error) = Failure::split(find_check_space_failure_description(&lines).unwrap());
        let m = m.expect("match");
        assert_eq!(m.lineno(), 1);
        assert_eq!(m.origin().as_str(), "direct match");
        assert!(error.is_none());
    }

    #[test]
    fn test_find_preamble_failure_local_changes_abort_first_line() {
        let lines = vec![
            "dpkg-source: error: aborting due to unexpected upstream changes, see /tmp/foo.diff\n",
        ];
        let (m, error) = Failure::split(find_preamble_failure_description(&lines).unwrap());
        assert_eq!(m.expect("match").lineno(), 1);
        let error = error.expect("problem");
        assert_eq!(error.kind(), "unexpected-local-upstream-changes");
        assert_eq!(
            error.json(),
            serde_json::json!({"diff_file": "/tmp/foo.diff", "files": []})
        );
    }

    #[test]
    fn test_find_preamble_failure_local_changes_without_header() {
        let lines = vec![
            " foo/a.c\n",
            " foo/b.c\n",
            "dpkg-source: error: aborting due to unexpected upstream changes, see /tmp/foo.diff\n",
        ];
        let (_, error) = Failure::split(find_preamble_failure_description(&lines).unwrap());
        let error = error.expect("problem");
        assert_eq!(
            error.json(),
            serde_json::json!({"diff_file": "/tmp/foo.diff", "files": ["foo/b.c", "foo/a.c"]})
        );
    }

    #[test]
    fn test_find_preamble_failure_local_changes_header_without_newline() {
        let lines = vec![
            "first",
            "dpkg-source: info: local changes detected, the modified files are:",
            " foo/a.c",
            "dpkg-source: error: aborting due to unexpected upstream changes, see /tmp/foo.diff",
        ];
        let (_, error) = Failure::split(find_preamble_failure_description(&lines).unwrap());
        let error = error.expect("problem");
        assert_eq!(
            error.json(),
            serde_json::json!({"diff_file": "/tmp/foo.diff", "files": ["foo/a.c"]})
        );
    }

    #[test]
    fn test_find_preamble_failure_bad_version_first_line() {
        let lines = vec!["E: Bad version unknown in /build/foo\n"];
        let (m, error) = Failure::split(find_preamble_failure_description(&lines).unwrap());
        assert!(m.is_none());
        assert!(error.is_none());
    }

    #[test]
    fn test_find_preamble_failure_bad_version_second_line() {
        let lines = vec![
            "LINE: foo (1.0-a-) unstable; urgency=medium\n",
            "E: Bad version unknown in /build/foo\n",
        ];
        let (m, error) = Failure::split(find_preamble_failure_description(&lines).unwrap());
        assert!(m.is_none());
        assert!(error.is_none());
    }

    fn preamble(lines: &[&str]) -> serde_json::Value {
        match find_preamble_failure_description(lines) {
            Ok(f) => crate::failure_json(f.as_ref()),
            Err(e) => serde_json::json!({"error": e.to_string()}),
        }
    }

    #[test]
    fn test_preamble_empty() {
        assert_eq!(preamble(&[]), serde_json::json!(null));
    }

    #[test]
    fn test_preamble_local_changes() {
        assert_eq!(
            preamble(&[
                "dpkg-source: info: using options from foo/debian/source/options\n",
                "dpkg-source: info: local changes detected, the modified files are:\n",
                " foo/a.c\n",
                " foo/b.c\n",
                "dpkg-source: error: aborting due to unexpected upstream changes, see /tmp/foo.diff.abc\n",
                "dpkg-source: info: you can integrate the local changes with dpkg-source --commit\n",
            ]),
            serde_json::json!({"lines":["dpkg-source: error: aborting due to unexpected upstream changes, see /tmp/foo.diff.abc\n"],"offsets":[4],"origin":"direct regex","problem":{"details":{"diff_file":"/tmp/foo.diff.abc","files":["foo/b.c","foo/a.c"]},"kind":"unexpected-local-upstream-changes"}}),
        );
    }

    #[test]
    fn test_preamble_local_changes_header_first_line() {
        assert_eq!(
            preamble(&[
                "dpkg-source: info: local changes detected, the modified files are:\n",
                " foo/a.c\n",
                " foo/b.c\n",
                "dpkg-source: error: aborting due to unexpected upstream changes, see /tmp/foo.diff.abc\n",
            ]),
            serde_json::json!({"lines":["dpkg-source: error: aborting due to unexpected upstream changes, see /tmp/foo.diff.abc\n"],"offsets":[3],"origin":"direct regex","problem":{"details":{"diff_file":"/tmp/foo.diff.abc","files":["foo/b.c","foo/a.c"]},"kind":"unexpected-local-upstream-changes"}}),
        );
    }

    #[test]
    fn test_preamble_local_changes_header_without_newline() {
        assert_eq!(
            preamble(&[
                "first",
                "dpkg-source: info: local changes detected, the modified files are:",
                " foo/a.c",
                "dpkg-source: error: aborting due to unexpected upstream changes, see /tmp/foo.diff.abc",
            ]),
            serde_json::json!({"lines":["dpkg-source: error: aborting due to unexpected upstream changes, see /tmp/foo.diff.abc"],"offsets":[3],"origin":"direct regex","problem":{"details":{"diff_file":"/tmp/foo.diff.abc","files":["foo/a.c"]},"kind":"unexpected-local-upstream-changes"}}),
        );
    }

    #[test]
    fn test_preamble_unrepresentable_changes() {
        assert_eq!(
            preamble(&["dpkg-source: error: unrepresentable changes to source\n"]),
            serde_json::json!({"lines":["dpkg-source: error: unrepresentable changes to source\n"],"offsets":[0],"origin":"direct match","problem":{"details":null,"kind":"unrepresentable-local-changes"}}),
        );
        assert_eq!(
            preamble(&["dpkg-source: error: unrepresentable changes to source"]),
            serde_json::json!({"lines":["dpkg-source: error: unrepresentable changes to source"],"offsets":[0],"origin":"direct match","problem":{"details":null,"kind":"unrepresentable-local-changes"}}),
        );
    }

    #[test]
    fn test_preamble_unwanted_binary_files() {
        assert_eq!(
            preamble(&["dpkg-source: error: detected 1 unwanted binary file (add it in debian/source/include-binaries to allow its inclusion).\n"]),
            serde_json::json!({"lines":["dpkg-source: error: detected 1 unwanted binary file (add it in debian/source/include-binaries to allow its inclusion).\n"],"offsets":[0],"origin":"direct regex","problem":{"details":null,"kind":"unwanted-binary-files"}}),
        );
    }

    #[test]
    fn test_preamble_missing_control_file() {
        assert_eq!(
            preamble(&["dpkg-source: error: cannot read foo-1.0/debian/control: No such file or directory\n"]),
            serde_json::json!({"lines":["dpkg-source: error: cannot read foo-1.0/debian/control: No such file or directory\n"],"offsets":[0],"origin":"direct regex","problem":{"details":null,"kind":"missing-control-file"}}),
        );
    }

    #[test]
    fn test_preamble_dpkg_source_no_space() {
        assert_eq!(
            preamble(&["dpkg-source: error: cannot write foo.tar: No space left on device\n"]),
            serde_json::json!({"lines":["dpkg-source: error: cannot write foo.tar: No space left on device\n"],"offsets":[0],"origin":"direct regex","problem":{"details":{},"kind":"no-space-on-device"}}),
        );
    }

    #[test]
    fn test_preamble_tar_no_space() {
        assert_eq!(
            preamble(&["tar: foo/bar: Cannot write: No space left on device\n"]),
            serde_json::json!({"lines":["tar: foo/bar: Cannot write: No space left on device\n"],"offsets":[0],"origin":"direct regex","problem":{"details":{},"kind":"no-space-on-device"}}),
        );
    }

    #[test]
    fn test_preamble_binary_file_changed() {
        assert_eq!(
            preamble(&["dpkg-source: error: cannot represent change to foo/logo.png: binary file contents changed\n"]),
            serde_json::json!({"lines":["dpkg-source: error: cannot represent change to foo/logo.png: binary file contents changed\n"],"offsets":[0],"origin":"direct regex","problem":{"details":{"files":["foo/logo.png"]},"kind":"binary-file-changed"}}),
        );
    }

    #[test]
    fn test_preamble_source_format_unsupported_inc() {
        assert_eq!(
            preamble(&["dpkg-source: error: source package format '3.0 (git)' is not supported: Can't locate Dpkg/Source/Package/V3/Git.pm in @INC (you may need to install the Dpkg::Source::Package::V3::Git module) (@INC contains: /etc/perl /usr/share/perl5) at (eval 82) line 1.\n"]),
            serde_json::json!({"lines":["dpkg-source: error: source package format '3.0 (git)' is not supported: Can't locate Dpkg/Source/Package/V3/Git.pm in @INC (you may need to install the Dpkg::Source::Package::V3::Git module) (@INC contains: /etc/perl /usr/share/perl5) at (eval 82) line 1.\n"],"offsets":[0],"origin":"direct regex","problem":{"details":{"source_format":"3.0 (git)"},"kind":"source-format-unsupported"}}),
        );
    }

    #[test]
    fn test_preamble_failed_to_package_source() {
        assert_eq!(
            preamble(&["E: Failed to package source directory /build/foo-1.0\n"]),
            serde_json::json!({"lines":["E: Failed to package source directory /build/foo-1.0\n"],"offsets":[0],"origin":"direct regex","problem":{"details":{"reason":"/build/foo-1.0"},"kind":"dpkg-source-pack-failed"}}),
        );
    }

    #[test]
    fn test_preamble_bad_version() {
        assert_eq!(
            preamble(&[
                "dpkg-parsechangelog: warning:     debian/changelog(l1): version '1.0-a-' is invalid: revision number is empty\n",
                "LINE: foo (1.0-a-) unstable; urgency=medium\n",
                "E: Bad version unknown in /build/foo\n",
            ]),
            serde_json::json!({"lines":["E: Bad version unknown in /build/foo\n"],"offsets":[2],"origin":"direct regex","problem":{"details":{"reason":"revision number is empty","version":"1.0-a-"},"kind":"dpkg-bad-version"}}),
        );
    }

    #[test]
    fn test_preamble_bad_version_without_context() {
        assert_eq!(
            preamble(&[
                "something else\n",
                "LINE: foo (1.0-a-) unstable; urgency=medium\n",
                "E: Bad version unknown in /build/foo\n",
            ]),
            serde_json::json!(null),
        );
        assert_eq!(
            preamble(&[
                "dpkg-parsechangelog: warning:     debian/changelog(l1): version '1.0-a-' is invalid: revision number is empty\n",
                "something else\n",
                "E: Bad version unknown in /build/foo\n",
            ]),
            serde_json::json!(null),
        );
    }

    #[test]
    fn test_preamble_bad_version_falls_through() {
        assert_eq!(
            preamble(&[
                "something else\n",
                "E: Bad version unknown in Patch foo.patch does not apply (enforce with -f)\n",
            ]),
            serde_json::json!({"lines":["E: Bad version unknown in Patch foo.patch does not apply (enforce with -f)\n"],"offsets":[1],"origin":"direct regex","problem":{"details":{"patchname":"foo.patch"},"kind":"patch-application-failed"}}),
        );
    }

    #[test]
    fn test_preamble_patch_reject() {
        assert_eq!(
            preamble(&["dpkg-source: error: LC_ALL=C patch -t -F 0 -N -p1 -u -V never -E -b -B .pc/foo.patch/ --reject-file=- < foo.orig.abc/debian/patches/foo.patch subprocess returned exit status 1\n"]),
            serde_json::json!({"lines":["dpkg-source: error: LC_ALL=C patch -t -F 0 -N -p1 -u -V never -E -b -B .pc/foo.patch/ --reject-file=- < foo.orig.abc/debian/patches/foo.patch subprocess returned exit status 1\n"],"offsets":[0],"origin":"direct regex","problem":{"details":{"patchname":"foo.patch"},"kind":"patch-application-failed"}}),
        );
    }

    #[test]
    fn test_preamble_source_format_unbuildable() {
        assert_eq!(
            preamble(&["dpkg-source: error: can't build with source format '3.0 (quilt)': no upstream tarball found at ../foo_1.0.orig.tar.{bz2,gz,lzma,xz}\n"]),
            serde_json::json!({"lines":["dpkg-source: error: can't build with source format '3.0 (quilt)': no upstream tarball found at ../foo_1.0.orig.tar.{bz2,gz,lzma,xz}\n"],"offsets":[0],"origin":"direct regex","problem":{"details":{"reason":"no upstream tarball found at ../foo_1.0.orig.tar.{bz2,gz,lzma,xz}","source_format":"3.0 (quilt)"},"kind":"source-format-unbuildable"}}),
        );
    }

    #[test]
    fn test_preamble_patch_file_missing() {
        assert_eq!(
            preamble(&["dpkg-source: error: cannot read foo/debian/patches/foo.patch: No such file or directory\n"]),
            serde_json::json!({"lines":["dpkg-source: error: cannot read foo/debian/patches/foo.patch: No such file or directory\n"],"offsets":[0],"origin":"direct regex","problem":{"details":{"path":"foo/debian/patches/foo.patch"},"kind":"patch-file-missing"}}),
        );
    }

    #[test]
    fn test_preamble_source_format_unsupported() {
        assert_eq!(
            preamble(&[
                "dpkg-source: error: source package format '3.0 (foo)' is not supported: blah\n"
            ]),
            serde_json::json!({"lines":["dpkg-source: error: source package format '3.0 (foo)' is not supported: blah\n"],"offsets":[0],"origin":"direct regex","problem":{"details":{"source_format":"3.0 (foo)"},"kind":"source-format-unsupported"}}),
        );
    }

    #[test]
    fn test_preamble_source_format_unsupported_known_reason() {
        assert_eq!(
            preamble(&["dpkg-source: error: source package format '3.0 (foo)' is not supported: foo: No space left on device\n"]),
            serde_json::json!({"lines":["dpkg-source: error: source package format '3.0 (foo)' is not supported: foo: No space left on device\n"],"offsets":[0],"origin":"direct regex","problem":{"details":{},"kind":"no-space-on-device"}}),
        );
    }

    #[test]
    fn test_preamble_source_format_unsupported_match_error() {
        assert_eq!(
            preamble(&["dpkg-source: error: source package format '3.0 (foo)' is not supported: E: Build killed with signal TERM after 99999999999999999999 minutes of inactivity\n"]),
            serde_json::json!({"error":"invalid integer at line 1 (direct regex (E: Build killed with signal TERM after ([0-9]+) minutes of inactivity))"}),
        );
    }

    #[test]
    fn test_preamble_missing_revision() {
        assert_eq!(
            preamble(&["breezy.errors.NoSuchRevision: CHKInventoryRepository('file:///foo/.bzr/repository/') has no revision b'jelmer@example.com-1'\n"]),
            serde_json::json!({"lines":["breezy.errors.NoSuchRevision: CHKInventoryRepository('file:///foo/.bzr/repository/') has no revision b'jelmer@example.com-1'\n"],"offsets":[0],"origin":"direct regex","problem":{"details":{"revision":"jelmer@example.com-1"},"kind":"missing-revision"}}),
        );
    }

    #[test]
    fn test_preamble_pristine_tar_tree_missing() {
        assert_eq!(
            preamble(&["fatal: ambiguous argument 'upstream/1.0': unknown revision or path not in the working tree.\n"]),
            serde_json::json!({"lines":["fatal: ambiguous argument 'upstream/1.0': unknown revision or path not in the working tree.\n"],"offsets":[0],"origin":"direct regex","problem":{"details":{"treeish":"upstream/1.0"},"kind":"pristine-tar-missing-tree"}}),
        );
    }

    #[test]
    fn test_preamble_generic_dpkg_source_error() {
        assert_eq!(
            preamble(&["dpkg-source: error: something went wrong\n"]),
            serde_json::json!({"lines":["dpkg-source: error: something went wrong\n"],"offsets":[0],"origin":"direct regex","problem":{"details":{"reason":"something went wrong"},"kind":"dpkg-source-pack-failed"}}),
        );
    }

    #[test]
    fn test_preamble_generic_dpkg_source_error_earliest_wins() {
        assert_eq!(
            preamble(&[
                "dpkg-source: error: first\n",
                "other\n",
                "dpkg-source: error: second\n",
            ]),
            serde_json::json!({"lines":["dpkg-source: error: first\n"],"offsets":[0],"origin":"direct regex","problem":{"details":{"reason":"first"},"kind":"dpkg-source-pack-failed"}}),
        );
    }

    #[test]
    fn test_preamble_specific_error_before_generic() {
        assert_eq!(
            preamble(&[
                "tar: foo: Cannot write: No space left on device\n",
                "dpkg-source: error: second\n",
            ]),
            serde_json::json!({"lines":["tar: foo: Cannot write: No space left on device\n"],"offsets":[0],"origin":"direct regex","problem":{"details":{},"kind":"no-space-on-device"}}),
        );
    }

    #[test]
    fn test_preamble_latest_specific_error_wins() {
        assert_eq!(
            preamble(&[
                "dpkg-source: error: unrepresentable changes to source\n",
                "tar: foo: Cannot write: No space left on device\n",
            ]),
            serde_json::json!({"lines":["tar: foo: Cannot write: No space left on device\n"],"offsets":[1],"origin":"direct regex","problem":{"details":{},"kind":"no-space-on-device"}}),
        );
    }

    #[test]
    fn test_preamble_control_file_before_patch_file() {
        assert_eq!(
            preamble(&[
                "dpkg-source: error: cannot read foo/debian/control: No such file or directory\n"
            ]),
            serde_json::json!({"lines":["dpkg-source: error: cannot read foo/debian/control: No such file or directory\n"],"offsets":[0],"origin":"direct regex","problem":{"details":null,"kind":"missing-control-file"}}),
        );
    }

    #[test]
    fn test_preamble_inc_before_generic_unsupported() {
        assert_eq!(
            preamble(&["dpkg-source: error: source package format '3.0 (git)' is not supported: Can't locate Foo.pm in @INC (you may need to install the Foo module) (@INC contains: /x) at (eval 1) line 2.\n"]),
            serde_json::json!({"lines":["dpkg-source: error: source package format '3.0 (git)' is not supported: Can't locate Foo.pm in @INC (you may need to install the Foo module) (@INC contains: /x) at (eval 1) line 2.\n"],"offsets":[0],"origin":"direct regex","problem":{"details":{"source_format":"3.0 (git)"},"kind":"source-format-unsupported"}}),
        );
    }

    #[test]
    fn test_preamble_scans_last_100_lines() {
        let mut lines = vec!["dpkg-source: error: unrepresentable changes to source\n"];
        lines.extend(std::iter::repeat_n("filler\n", 99));
        assert_eq!(
            preamble(&lines),
            serde_json::json!({"lines":["dpkg-source: error: unrepresentable changes to source\n"],"offsets":[0],"origin":"direct match","problem":{"details":null,"kind":"unrepresentable-local-changes"}})
        );
        lines.push("filler\n");
        assert_eq!(preamble(&lines), serde_json::json!(null));
    }

    #[test]
    fn test_preamble_no_match() {
        assert_eq!(preamble(&["foo\n", "bar\n"]), serde_json::json!(null),);
    }

    #[test]
    fn test_creation_session_error_chroot_not_found() {
        assert_eq!(
            crate::failure_json(
                find_creation_session_error(&[
                    "E: Chroot for distribution unstable, architecture amd64 not found\n"
                ])
                .as_ref()
            ),
            serde_json::json!({"lines":["E: Chroot for distribution unstable, architecture amd64 not found\n"],"offsets":[0],"origin":"direct regex","problem":{"details":{"chroot":"unstable-amd64-sbuild"},"kind":"chroot-not-found"}}),
        );
    }

    #[test]
    fn test_creation_session_error_chroot_without_newline() {
        assert_eq!(
            crate::failure_json(
                find_creation_session_error(&[
                    "E: Chroot for distribution unstable, architecture amd64 not found"
                ])
                .as_ref()
            ),
            serde_json::json!({"lines":["E: Chroot for distribution unstable, architecture amd64 not found"],"offsets":[0],"origin":"direct regex","problem":null}),
        );
    }

    #[test]
    fn test_creation_session_error_generic() {
        assert_eq!(
            crate::failure_json(
                find_creation_session_error(&["I: foo\n", "E: something\n", "I: bar\n"]).as_ref()
            ),
            serde_json::json!({"lines":["E: something\n"],"offsets":[1],"origin":"direct regex","problem":null}),
        );
    }

    #[test]
    fn test_creation_session_error_earliest_wins() {
        assert_eq!(
            crate::failure_json(
                find_creation_session_error(&[
                    "E: first\n",
                    "E: Chroot for distribution unstable, architecture amd64 not found\n"
                ])
                .as_ref()
            ),
            serde_json::json!({"lines":["E: first\n"],"offsets":[0],"origin":"direct regex","problem":null}),
        );
        assert_eq!(
            crate::failure_json(
                find_creation_session_error(&[
                    "E: Chroot for distribution unstable, architecture amd64 not found\n",
                    "E: second\n"
                ])
                .as_ref()
            ),
            serde_json::json!({"lines":["E: Chroot for distribution unstable, architecture amd64 not found\n"],"offsets":[0],"origin":"direct regex","problem":{"details":{"chroot":"unstable-amd64-sbuild"},"kind":"chroot-not-found"}}),
        );
    }

    #[test]
    fn test_creation_session_error_no_space() {
        assert_eq!(
            crate::failure_json(
                find_creation_session_error(&[
                    "E: first\n",
                    "mkdir: cannot create directory '/foo': No space left on device\n",
                    "E: second\n"
                ])
                .as_ref()
            ),
            serde_json::json!({"lines":["mkdir: cannot create directory '/foo': No space left on device\n"],"offsets":[1],"origin":"direct regex","problem":{"details":{},"kind":"no-space-on-device"}}),
        );
        assert_eq!(
            crate::failure_json(
                find_creation_session_error(&[
                    "mkdir: cannot create directory '/foo': No space left on device\n",
                    "E: second\n"
                ])
                .as_ref()
            ),
            serde_json::json!({"lines":["mkdir: cannot create directory '/foo': No space left on device\n"],"offsets":[0],"origin":"direct regex","problem":{"details":{},"kind":"no-space-on-device"}}),
        );
        assert_eq!(
            crate::failure_json(
                find_creation_session_error(&[
                    "mkdir: cannot create directory '/foo': No space left on device"
                ])
                .as_ref()
            ),
            serde_json::json!(null),
        );
    }

    #[test]
    fn test_creation_session_error_none() {
        assert_eq!(
            crate::failure_json(find_creation_session_error(&[]).as_ref()),
            serde_json::json!(null),
        );
        assert_eq!(
            crate::failure_json(find_creation_session_error(&["I: foo\n"]).as_ref()),
            serde_json::json!(null),
        );
    }

    #[test]
    fn test_arch_check_failure_description() {
        assert_eq!(
            crate::failure_json(find_arch_check_failure_description(&[
                "foo\n",
                "E: dsc: amd64 not in arch list or does not match any arch wildcards: arm64 armhf -- skipping\n",
                "E: dsc: i386 not in arch list or does not match any arch wildcards: arm64 -- skipping\n",
            ]).as_ref()),
            serde_json::json!({"lines":["E: dsc: amd64 not in arch list or does not match any arch wildcards: arm64 armhf -- skipping\n"],"offsets":[1],"origin":"direct regex","problem":{"details":{"arch":"amd64","arch_list":["arm64","armhf"]},"kind":"arch-not-in-list"}}),
        );
    }

    #[test]
    fn test_arch_check_failure_description_no_match() {
        assert_eq!(
            crate::failure_json(find_arch_check_failure_description(&["foo\n", "bar\n"]).as_ref()),
            serde_json::json!({"lines":["bar\n"],"offsets":[1],"origin":"direct regex","problem":null}),
        );
    }

    #[test]
    fn test_check_space_failure_description() {
        assert_eq!(
            crate::failure_json(
                find_check_space_failure_description(&[
                    "foo\n",
                    "E: Disk space is probably not sufficient for building.\n",
                    "I: Source needs 1000 KiB, while 500 KiB is free.\n",
                ])
                .unwrap()
                .as_ref()
            ),
            serde_json::json!({"lines":["E: Disk space is probably not sufficient for building.\n"],"offsets":[1],"origin":"direct regex","problem":{"details":{"free":500,"needed":1000},"kind":"insufficient-disk-space"}}),
        );
    }

    #[test]
    fn test_check_space_failure_description_without_sizes() {
        assert_eq!(
            crate::failure_json(
                find_check_space_failure_description(&[
                    "E: Disk space is probably not sufficient for building.\n",
                    "I: something else\n",
                ])
                .unwrap()
                .as_ref()
            ),
            serde_json::json!({"lines":["E: Disk space is probably not sufficient for building.\n"],"offsets":[0],"origin":"direct match","problem":null}),
        );
    }

    #[test]
    fn test_check_space_failure_description_none() {
        assert_eq!(
            crate::failure_json(
                find_check_space_failure_description(&[
                    "E: Disk space is probably not sufficient for building.",
                    "I: Source needs 1000 KiB, while 500 KiB is free.\n",
                ])
                .unwrap()
                .as_ref()
            ),
            serde_json::json!(null),
        );
    }
}
