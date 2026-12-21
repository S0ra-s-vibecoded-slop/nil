pub(crate) fn plain_args(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| (*arg).to_string()).collect()
}

pub(crate) fn with_args(
    prefix: &[&str],
    rest: impl IntoIterator<Item = String>,
) -> Vec<String> {
    let mut args = plain_args(prefix);
    args.extend(rest);
    args
}

pub(crate) fn concat_args(prefix: &[String], rest: &[String]) -> Vec<String> {
    let mut args = prefix.to_vec();
    args.extend(rest.iter().cloned());
    args
}

pub(crate) fn append_yes(args: &mut Vec<String>, yes: bool) {
    if yes {
        args.push("-y".to_string());
    }
}
