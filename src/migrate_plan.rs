//! Which files are migrations, in which order they run, and which are still to be applied.
//! Shared with the build script, which embeds the files in this order.

/// A migration is `sql/[0-8]*.sql`. `99_smoke.sql` is a test, never a migration.
pub fn is_migration(name: &str) -> bool {
    name.ends_with(".sql")
        && name
            .chars()
            .next()
            .is_some_and(|c| ('0'..='8').contains(&c))
}

/// The migrations among `names`, in the order they are applied: by name.
pub fn ordered<S: AsRef<str>>(names: &[S]) -> Vec<String> {
    let mut out: Vec<String> = names
        .iter()
        .map(|n| n.as_ref().to_string())
        .filter(|n| is_migration(n))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The files still to apply: those of `files` (in their order) that `done` does not name.
/// A recorded name that is no file any more is ignored.
pub fn pending<'a, S: AsRef<str>>(files: &[&'a str], done: &[S]) -> Vec<&'a str> {
    files
        .iter()
        .copied()
        .filter(|f| !done.iter().any(|d| d.as_ref() == *f))
        .collect()
}

/// Recorded migrations that are no files of this build: the database was made by another
/// schema (an earlier baseline, or a newer build). Nothing may be applied on top of that.
pub fn foreign<S: AsRef<str>>(files: &[&str], done: &[S]) -> Vec<String> {
    let mut out: Vec<String> = done
        .iter()
        .map(|d| d.as_ref().to_string())
        .filter(|d| is_migration(d) && !files.contains(&d.as_str()))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// What to say when `foreign` finds something.
pub fn foreign_message(foreign: &[String]) -> String {
    format!(
        "this database was not made by this schema (it has applied {}). Schema v2 has no \
         upgrade from an earlier schema: create an empty database and migrate that \
         (README, \"Upgrading\")",
        foreign.join(", ")
    )
}

#[cfg(test)]
#[path = "migrate_plan_tests.rs"]
mod tests;
