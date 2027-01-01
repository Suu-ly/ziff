use super::*;
use crate::{git, store::Side};
use anyhow::{Context, bail};
use std::path::{Component, Path};

pub(super) fn comparison(args: &Arguments) -> Result<Intent> {
    if args.is_empty() {
        return Ok(Intent::Resume);
    }
    let pin = |name: &str| -> Result<Option<String>> {
        match args.get(name).map(String::as_str) {
            Some("latest") if name == "target-rev" => Ok(Some(EXPLICIT_LATEST.into())),
            None | Some("latest") => Ok(None),
            Some("worktree") => Ok(Some(git::WORKTREE.into())),
            Some(rev) => {
                ensure!(!rev.starts_with([':', '-', '^']), "Invalid revision {rev}");
                Ok(Some(rev.into()))
            }
        }
    };
    Ok(Intent::Compare {
        direct: match args.get("mode").map(String::as_str) {
            Some("direct") => true,
            Some("auto") | None => false,
            _ => bail!("Expected --mode auto or direct"),
        },
        source: args.get("source").cloned().unwrap_or_default(),
        target: args.get("target").cloned().unwrap_or_default(),
        source_rev: pin("source-rev")?,
        target_rev: pin("target-rev")?,
    })
}

fn range(value: &str) -> Result<(usize, usize)> {
    let (first, last) = value.split_once('-').unwrap_or((value, value));
    let first = first.parse::<usize>()?;
    let last = last.parse::<usize>()?;
    ensure!(first > 0 && last > 0, "Positions must be one-based");
    Ok((first, last))
}

pub(super) fn note(args: &Arguments) -> Result<Intent> {
    let path = PathBuf::from(&args["file"]);
    ensure!(
        path.components().all(|c| matches!(c, Component::Normal(_))),
        "Expected a repository-relative file path"
    );
    let side = match args["side"].as_str() {
        "base" => Side::Base,
        "source" => Side::Source,
        _ => bail!("Expected --side source or base"),
    };
    let (first, last) = range(&args["lines"])?;
    ensure!(last >= first, "Reversed line range");
    let mut position = Position {
        path: Some(path),
        side: Some(side),
        start_line: Some(first),
        end_line: Some(last),
        ..Default::default()
    };
    if let Some(value) = args.get("columns") {
        let (start, end) = range(value)?;
        ensure!(
            first != last || start < end,
            "Empty or reversed column range"
        );
        position.start_column = Some(start);
        position.end_column = Some(end);
    }
    Ok(Intent::AddNote {
        review: args["review"].clone(),
        position,
        message: args["message"].trim().into(),
    })
}

fn git_arguments(tokens: &[String]) -> Result<Arguments> {
    let (target, source, direct) = match tokens {
        [target, source] => (target.as_str(), source.as_str(), true),
        [one] => {
            if let Some((a, b)) = one.split_once("...") {
                (a, b, false)
            } else if let Some((a, b)) = one.split_once("..") {
                (a, b, true)
            } else {
                (one.as_str(), "HEAD", true)
            }
        }
        [] => return Ok(Arguments::new()),
        _ => bail!("Expected at most two Git revisions"),
    };
    let head = |s: &str| {
        if s.is_empty() {
            "HEAD".to_owned()
        } else {
            s.to_owned()
        }
    };
    let mut args = Arguments::from([
        ("target".into(), head(target)),
        ("source".into(), head(source)),
    ]);
    if direct {
        args.insert("mode".into(), "direct".into());
    }
    Ok(args)
}

fn action_arguments(spec: &Action, tokens: &[String]) -> Result<Arguments> {
    let mut args = Arguments::new();
    let mut tokens = tokens.iter();
    while let Some(token) = tokens.next() {
        let (key, value) = if let Some(key) = token.strip_prefix("--") {
            (
                key,
                tokens
                    .next()
                    .with_context(|| format!("Missing value for {token}"))?,
            )
        } else if spec.inputs.iter().any(|i| i.name == "url") {
            ("url", token)
        } else {
            bail!("Unexpected argument {token}");
        };
        ensure!(
            args.insert(key.into(), value.clone()).is_none(),
            "Repeated option --{key}"
        );
    }
    Ok(args)
}

fn checkout_arguments(
    mut directory: PathBuf,
    mut tokens: &[String],
) -> Result<(PathBuf, &[String])> {
    while let Some(path) = tokens.first().and_then(|t| t.strip_prefix("-C")) {
        tokens = &tokens[1..];
        let path = if path.is_empty() {
            let dir = tokens.first().context("Missing path after -C")?;
            tokens = &tokens[1..];
            dir
        } else {
            path
        };
        directory = directory
            .join(path)
            .canonicalize()
            .context("Cannot open checkout")?;
        ensure!(directory.is_dir(), "Expected a directory");
    }
    Ok((directory, tokens))
}

fn directory_argument(directory: &Path, token: &str) -> bool {
    directory.join(token).is_dir()
        && (Path::new(token).is_absolute()
            || token.starts_with("./")
            || git::git(
                directory,
                &[
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    "--end-of-options",
                    &format!("{token}^{{commit}}"),
                ],
            )
            .is_err())
}

fn invocation(
    registry: &Registry,
    mut directory: PathBuf,
    mut tokens: &[String],
) -> Result<Invocation> {
    let literal = tokens.first().is_some_and(|t| t == "--");
    if literal {
        tokens = &tokens[1..];
    }
    let named = registry
        .actions
        .iter()
        .filter(|(name, _)| {
            let parts = name.split_whitespace();
            !literal
                && tokens.len() >= parts.clone().count()
                && parts.zip(tokens).all(|(a, b)| a == b)
        })
        .max_by_key(|(name, _)| name.len());
    let (action, args) = if let Some((name, command)) = named {
        (
            name.clone(),
            action_arguments(&command.spec, &tokens[name.split_whitespace().count()..])?,
        )
    } else {
        ensure!(
            literal || !tokens.iter().any(|t| t.starts_with('-')),
            "Unknown option, see ziff --help"
        );
        if let [one] = tokens
            && directory_argument(&directory, one)
        {
            directory = directory.join(one).canonicalize()?;
            tokens = &[];
        }
        ("compare".into(), git_arguments(tokens)?)
    };
    let mut args = args;
    if action == "group apply" && args.get("plan").is_some_and(|v| v == "-") {
        args.insert("plan".into(), read_group_plan(std::io::stdin().lock())?);
    }
    let request = Invocation {
        version: VERSION,
        profile: registry.profile.into(),
        directory,
        action,
        args,
    };
    registry.resolve(&request)?;
    Ok(request)
}

fn read_group_plan(reader: impl std::io::Read) -> Result<String> {
    use std::io::Read;
    let mut plan = String::new();
    reader
        .take(ipc::MAX_MESSAGE + 1)
        .read_to_string(&mut plan)?;
    ensure!(
        plan.len() as u64 <= ipc::MAX_MESSAGE,
        "Group plan exceeds the CLI message limit"
    );
    Ok(plan)
}

fn execute(registry: &Registry, tokens: &[String], json: bool) -> Result<Value> {
    let (directory, tokens) = checkout_arguments(std::env::current_dir()?, tokens)?;
    if let Some(local) = registry.discovery(tokens, json)? {
        return Ok(local);
    }
    let mut request = invocation(registry, directory, tokens)?;
    if request.action == "compare" {
        request.directory = crate::operation::Operation::default()
            .checkout_root(&request.directory)
            .context("Not a Git checkout")?;
    }
    ipc::send(&request, registry.actions[&request.action].starts_viewer())
}

pub(crate) fn run_cli(registry: &Registry, args: impl Iterator<Item = std::ffi::OsString>) -> i32 {
    let Ok(mut tokens) = args
        .map(|arg| arg.into_string())
        .collect::<Result<Vec<_>, _>>()
    else {
        eprintln!("ziff: CLI arguments must be UTF-8");
        return 1;
    };
    // Global output flag may precede or follow the command. Avoid interpreting
    // a literal flag inside a message as an output request.
    let json = tokens.first().is_some_and(|s| s == "--json")
        || (tokens.last().is_some_and(|s| s == "--json")
            && tokens.iter().rev().nth(1).is_none_or(|s| s != "--message"));
    if json {
        if tokens[0] == "--json" {
            tokens.remove(0);
        } else {
            tokens.pop();
        }
    }
    let reply = execute(registry, &tokens, json)
        .unwrap_or_else(|e| error("command_failed", format!("{e:#}")));
    let failed = reply.get("error").is_some();
    if json {
        println!("{reply}");
    } else if let Some(text) = reply.as_str() {
        println!("{text}");
    } else if failed {
        eprintln!(
            "ziff: {}",
            reply["error"]["message"].as_str().unwrap_or("Failed")
        );
    } else {
        println!("{}", serde_json::to_string_pretty(&reply).unwrap());
    }
    i32::from(failed)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn parse(tokens: &[&str]) -> Result<Intent> {
        let registry = Registry::new(None);
        let args: Vec<_> = tokens.iter().map(|v| v.to_string()).collect();
        let (directory, args) = checkout_arguments(PathBuf::new(), &args)?;
        registry.resolve(&invocation(&registry, directory, args)?)
    }
    #[test]
    fn resume_only_without_comparison_arguments() {
        for args in [&[][..], &["compare"], &["-C", "."], &["./"]] {
            assert!(matches!(parse(args).unwrap(), Intent::Resume));
        }
        for option in [
            ["--source", "HEAD"],
            ["--source-rev", "latest"],
            ["--mode", "auto"],
        ] {
            assert!(matches!(
                parse(&["compare", option[0], option[1]]).unwrap(),
                Intent::Compare { .. }
            ));
        }
    }
    #[test]
    fn explicit_latest_target_is_distinct_from_automatic() {
        for (args, expected) in [
            (&["compare", "--source-rev", "HEAD~1"][..], None),
            (
                &[
                    "compare",
                    "--source-rev",
                    "HEAD~1",
                    "--target-rev",
                    "latest",
                ][..],
                Some(EXPLICIT_LATEST),
            ),
        ] {
            let Intent::Compare { target_rev, .. } = parse(args).unwrap() else {
                panic!()
            };
            assert_eq!(target_rev.as_deref(), expected);
        }
    }

    #[test]
    fn git_styles_keep_direct_comparisons_distinct() {
        for (args, target, source, direct) in [
            (&["main...topic"][..], "main", "topic", false),
            (&["main.."][..], "main", "HEAD", true),
            (&["...topic"][..], "HEAD", "topic", false),
            (&["main", "topic"][..], "main", "topic", true),
            (&["main"][..], "main", "HEAD", true),
        ] {
            let Intent::Compare {
                source: s,
                target: t,
                direct: is_direct,
                ..
            } = parse(args).unwrap()
            else {
                panic!()
            };
            assert_eq!(
                (t.as_str(), s.as_str(), is_direct),
                (target, source, direct)
            );
        }
    }
    #[test]
    fn discovery_is_local_with_or_without_checkout_flags() {
        let registry = Registry::new(None);
        let catalog = execute(
            &registry,
            &["-C".into(), ".".into(), "actions".into()],
            true,
        )
        .unwrap();
        assert_eq!(catalog["edition"], "standard");
        assert_eq!(catalog["version"], VERSION);
        let names: Vec<_> = catalog["actions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            ["compare", "group apply", "group list", "note add", "status"]
        );
    }
    #[test]
    fn groups_accept_json_paths_and_file_ids_and_bound_stdin() {
        let json = br#"{"groups":[{"name":"App","files":["app.rs",2]}]}"#;
        let plan = read_group_plan(&json[..]).unwrap();
        assert!(matches!(
            parse(&[
                "group",
                "apply",
                "--review",
                "abc",
                "--if-version",
                "12",
                "--plan",
                &plan
            ])
            .unwrap(),
            Intent::GroupApply { version: 12, .. }
        ));
        assert!(matches!(
            parse(&["group","list","--review","abc","--cursor","12:128"]).unwrap(),
            Intent::GroupList { cursor: Some(cursor), .. } if cursor == "12:128"
        ));
        assert!(read_group_plan(std::io::repeat(b'a')).is_err());
    }

    #[test]
    fn reject_invalid_input() {
        for tokens in [
            &["note", "add"][..],
            &["compare", "--unknown", "main"],
            &["compare", "--mode", "unknown"],
            &["compare", "--target", "a", "--target", "b"],
            &["-C"],
            &["status", "x"],
            &["group", "list"],
            &["group", "apply", "--review", "abc", "--plan", "{}"],
            &[
                "group",
                "apply",
                "--review",
                "abc",
                "--if-version",
                "1",
                "--plan",
                "bad",
            ],
        ] {
            assert!(parse(tokens).is_err());
        }
    }
}
