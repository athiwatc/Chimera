use crate::{Chimera, Harness, ListSessions, Project, codex, model::Session, opencode};
use anyhow::{Context, Result, ensure};
use futures_util::future::join_all;
use rmcp::service::{RequestContext, RoleServer};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{cmp::Reverse, collections::VecDeque, path::Path, time::Duration};

const PAGE: usize = 50;

pub struct Spelling<'a> {
    pub query: &'a Path,
    alias: Option<&'a Path>,
}

impl Spelling<'_> {
    // Backends can normalize their directory filter. Partition the results so
    // a session returned by both queries appears exactly once.
    pub fn includes(&self, cwd: Option<&str>) -> bool {
        self.alias
            .is_none_or(|alias| (self.query == alias) == (cwd.map(Path::new) == Some(alias)))
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
struct Position {
    native: Option<String>,
    consumed: usize,
}

#[derive(Deserialize, Serialize)]
struct Cursor {
    scope: String,
    positions: Vec<Option<Position>>,
}

struct Batch {
    rows: VecDeque<Session>,
    next: Option<String>,
}

impl Chimera {
    async fn batch(
        &self,
        h: Harness,
        project: &Project,
        spelling: &Spelling<'_>,
        archived: bool,
        pos: &Position,
        title: &str,
    ) -> Result<Batch> {
        ensure!(
            !archived || matches!(h, Harness::Codex),
            "The archive filter is available for Codex only."
        );
        let cursor = pos.native.as_deref();
        let (mut rows, next) = match h {
            Harness::Claude => {
                self.history
                    .list(&project.path, &project.alias, PAGE, cursor)
                    .await?
            }
            Harness::Codex => {
                codex::list(
                    &self.codex_bin,
                    &project.path,
                    PAGE,
                    archived,
                    cursor,
                    spelling,
                )
                .await?
            }
            Harness::Opencode => {
                opencode::list(&self.opencode_bin, &project.path, PAGE, cursor, spelling).await?
            }
        };
        ensure!(
            rows.len() <= PAGE
                && next.as_ref().is_none_or(|s| !s.is_empty()
                    && s.len() <= 4096
                    && Some(s) != pos.native.as_ref()),
            "Harness returned an invalid discovery page."
        );
        rows.retain(|row| row.title.to_lowercase().contains(title));
        rows.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then(a.id.cmp(&b.id)));
        Ok(Batch {
            rows: rows.into_iter().skip(pos.consumed).collect(),
            next,
        })
    }

    pub(super) async fn list_history(
        &self,
        args: ListSessions,
        ctx: &RequestContext<RoleServer>,
    ) -> Result<Value> {
        ensure!(
            (1..=PAGE).contains(&args.limit),
            "limit must be between 1 and 50."
        );
        let project = self.context(ctx).await?;
        let providers = args.harness.map_or_else(
            || vec![Harness::Claude, Harness::Codex, Harness::Opencode],
            |h| vec![h],
        );
        let mut sources = Vec::new();
        for h in providers {
            let alias = (!matches!(h, Harness::Claude) && project.alias != project.path)
                .then_some(project.alias.as_path());
            sources.push((
                h,
                Spelling {
                    query: &project.path,
                    alias,
                },
            ));
            if let Some(query) = alias {
                sources.push((h, Spelling { query, alias }))
            }
        }
        let scope = crate::model::digest(&serde_json::to_vec(&(
            &project.path,
            &project.alias,
            args.harness,
            args.archived,
            &args.title,
        ))?);
        let mut cursor = match args.cursor {
            Some(raw) => {
                ensure!(raw.len() <= 131072, "Invalid discovery cursor.");
                let c: Cursor = serde_json::from_str(&raw).context("Invalid discovery cursor.")?;
                ensure!(
                    c.scope == scope
                        && c.positions.len() == sources.len()
                        && c.positions.iter().flatten().all(|p| p.consumed <= PAGE
                            && p.native.as_ref().is_none_or(|s| s.len() <= 4096)),
                    "Use the cursor from this project and search."
                );
                c
            }
            None => Cursor {
                scope,
                positions: vec![Some(Position::default()); sources.len()],
            },
        };
        let title = args.title.unwrap_or_default().to_lowercase();
        let requests = sources
            .iter()
            .zip(&cursor.positions)
            .map(|((h, spelling), pos)| {
                let project = &project;
                let title = &title;
                async move {
                    let pos = pos.as_ref()?;
                    Some(
                        tokio::time::timeout(
                            Duration::from_secs(10),
                            self.batch(*h, project, spelling, args.archived, pos, title),
                        )
                        .await
                        .unwrap_or_else(|_| Err(anyhow::anyhow!("Harness timed out."))),
                    )
                }
            });
        let mut batches = Vec::new();
        let mut errors = Vec::new();
        for (i, result) in join_all(requests).await.into_iter().enumerate() {
            let batch = match result {
                Some(Ok(batch)) => Some(batch),
                Some(Err(e)) if args.harness.is_some() => return Err(e),
                Some(Err(e)) => {
                    cursor.positions[i] = None;
                    errors.push(json!({"harness":sources[i].0,"error":e.to_string()}));
                    None
                }
                None => None,
            };
            batches.push(batch)
        }
        let mut sessions = Vec::new();
        // A source's next unseen row might precede every buffered candidate.
        // Return a continuation here to keep each request bounded and ordered.
        while sessions.len() < args.limit
            && !batches
                .iter()
                .flatten()
                .any(|b| b.rows.is_empty() && b.next.is_some())
        {
            let best = batches
                .iter()
                .enumerate()
                .filter_map(|(i, b)| {
                    let row = b.as_ref()?.rows.front()?;
                    Some((Reverse(&row.updated_at), i, &row.id))
                })
                .min()
                .map(|(_, i, _)| i);
            let Some(i) = best else { break };
            let item = batches[i].as_mut().unwrap().rows.pop_front().unwrap();
            let mut row = serde_json::to_value(item)?;
            row["harness"] = json!(sources[i].0);
            sessions.push(row);
            cursor.positions[i].as_mut().unwrap().consumed += 1;
        }
        for (pos, batch) in cursor.positions.iter_mut().zip(batches) {
            if let Some(b) = batch
                && b.rows.is_empty()
            {
                *pos = b.next.map(|native| Position {
                    native: Some(native),
                    consumed: 0,
                });
            }
        }
        let next = cursor
            .positions
            .iter()
            .any(Option::is_some)
            .then(|| serde_json::to_string(&cursor))
            .transpose()?;
        Ok(json!({"harness":args.harness,"sessions":sessions,"nextCursor":next,"errors":errors}))
    }
}
