//! Typed arrow validation, cycle prevention, and a ranked linear projection.

use std::collections::{HashMap, HashSet, VecDeque};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::cas::BlockKind;
use crate::manifest::{ArrowEntry, BlockEntry, BlockRole, CanvasManifest};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GraphError {
    MissingBlock(Uuid),
    InvalidConnection { from: BlockKind, to: BlockKind },
    SelfConnection,
    Cycle,
    DuplicateConnection,
}

impl std::fmt::Display for GraphError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingBlock(id) => write!(f, "block {id} does not exist"),
            Self::InvalidConnection { from, to } => {
                write!(f, "cannot connect {} to {}", kind_name(from), kind_name(to))
            }
            Self::SelfConnection => write!(f, "a block cannot connect to itself"),
            Self::Cycle => write!(f, "connection would create a dependency cycle"),
            Self::DuplicateConnection => write!(f, "connection already exists"),
        }
    }
}

impl std::error::Error for GraphError {}

fn kind_name(kind: &BlockKind) -> &'static str {
    match kind {
        BlockKind::Text => "text",
        BlockKind::Code => "code",
        BlockKind::Table => "table",
    }
}

/// Validate the connection contract and append the arrow if it is valid.
pub fn connect(
    manifest: &mut CanvasManifest,
    from_uuid: Uuid,
    to_uuid: Uuid,
    binding: impl Into<String>,
) -> Result<ArrowEntry, GraphError> {
    if from_uuid == to_uuid {
        return Err(GraphError::SelfConnection);
    }
    let from = manifest
        .block(&from_uuid)
        .ok_or(GraphError::MissingBlock(from_uuid))?;
    let to = manifest
        .block(&to_uuid)
        .ok_or(GraphError::MissingBlock(to_uuid))?;
    validate_kinds(&from.kind, &to.kind)?;
    if manifest
        .arrows
        .iter()
        .any(|arrow| arrow.from_uuid == from_uuid && arrow.to_uuid == to_uuid)
    {
        return Err(GraphError::DuplicateConnection);
    }
    if has_path(manifest, to_uuid, from_uuid) {
        return Err(GraphError::Cycle);
    }

    let arrow = ArrowEntry {
        id: unique_arrow_id(manifest),
        from_uuid,
        to_uuid,
        binding: sanitize_binding(&binding.into()),
    };
    manifest.arrows.push(arrow.clone());
    Ok(arrow)
}

fn validate_kinds(from: &BlockKind, to: &BlockKind) -> Result<(), GraphError> {
    let allowed = matches!(from, BlockKind::Text)
        || matches!(
            (from, to),
            (BlockKind::Table, BlockKind::Code) | (BlockKind::Code, BlockKind::Table)
        );
    if allowed {
        Ok(())
    } else {
        Err(GraphError::InvalidConnection {
            from: *from,
            to: *to,
        })
    }
}

fn unique_arrow_id(manifest: &CanvasManifest) -> String {
    let ids: HashSet<&str> = manifest
        .arrows
        .iter()
        .map(|arrow| arrow.id.as_str())
        .collect();
    let mut suffix = manifest.arrows.len() + 1;
    loop {
        let candidate = format!("arrow-{suffix}");
        if !ids.contains(candidate.as_str()) {
            return candidate;
        }
        suffix += 1;
    }
}

fn has_path(manifest: &CanvasManifest, start: Uuid, target: Uuid) -> bool {
    let mut stack = vec![start];
    let mut visited = HashSet::new();
    while let Some(current) = stack.pop() {
        if current == target {
            return true;
        }
        if visited.insert(current) {
            stack.extend(
                manifest
                    .arrows
                    .iter()
                    .filter(|arrow| arrow.from_uuid == current)
                    .map(|arrow| arrow.to_uuid),
            );
        }
    }
    false
}

/// Produce longest-path ranks for the linear projection. `want` and
/// `derived` blocks share a final output row; text annotations follow the
/// first explicitly linked block.
pub fn linear_layout(manifest: &CanvasManifest) -> Result<LinearLayout, GraphError> {
    let all_ids: HashSet<Uuid> = manifest.blocks.iter().map(|block| block.uuid).collect();
    let visible_blocks: Vec<&BlockEntry> = manifest
        .blocks
        .iter()
        .filter(|block| !block.hidden)
        .collect();
    let ids: HashSet<Uuid> = visible_blocks.iter().map(|block| block.uuid).collect();
    let mut outgoing: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
    let mut incoming: HashMap<Uuid, usize> = HashMap::new();
    for block in &visible_blocks {
        outgoing.entry(block.uuid).or_default();
        incoming.entry(block.uuid).or_insert(0);
    }
    for arrow in &manifest.arrows {
        if !all_ids.contains(&arrow.from_uuid) {
            return Err(GraphError::MissingBlock(arrow.from_uuid));
        }
        if !all_ids.contains(&arrow.to_uuid) {
            return Err(GraphError::MissingBlock(arrow.to_uuid));
        }
        if !ids.contains(&arrow.from_uuid) || !ids.contains(&arrow.to_uuid) {
            continue;
        }
        let source = manifest
            .block(&arrow.from_uuid)
            .expect("validated arrow source exists");
        if source.kind == BlockKind::Text {
            continue; // annotations group cards but do not affect dependency depth
        }
        outgoing
            .entry(arrow.from_uuid)
            .or_default()
            .push(arrow.to_uuid);
        *incoming.entry(arrow.to_uuid).or_default() += 1;
    }

    let mut queue: VecDeque<Uuid> = visible_blocks
        .iter()
        .filter(|block| incoming.get(&block.uuid).copied().unwrap_or(0) == 0)
        .map(|block| block.uuid)
        .collect();
    let mut indegree = incoming;
    let mut ranks: HashMap<Uuid, usize> = ids.iter().map(|id| (*id, 0)).collect();
    let mut visited = 0;
    while let Some(node) = queue.pop_front() {
        visited += 1;
        for &next in outgoing.get(&node).map(Vec::as_slice).unwrap_or_default() {
            let next_rank = ranks.get(&node).copied().unwrap_or(0) + 1;
            ranks
                .entry(next)
                .and_modify(|rank| *rank = (*rank).max(next_rank));
            if let Some(degree) = indegree.get_mut(&next) {
                *degree -= 1;
                if *degree == 0 {
                    queue.push_back(next);
                }
            }
        }
    }
    if visited != visible_blocks.len() {
        return Err(GraphError::Cycle);
    }

    let output_rank = visible_blocks
        .iter()
        .filter(|block| {
            !matches!(block.role, BlockRole::Want | BlockRole::Derived)
                || !outgoing
                    .get(&block.uuid)
                    .is_some_and(|targets| targets.is_empty())
        })
        .filter_map(|block| ranks.get(&block.uuid).copied())
        .max()
        .unwrap_or(0)
        + 1;
    for block in &visible_blocks {
        if matches!(block.role, BlockRole::Want | BlockRole::Derived)
            && outgoing
                .get(&block.uuid)
                .is_some_and(|targets| targets.is_empty())
        {
            ranks.insert(block.uuid, output_rank);
        }
    }

    for block in &visible_blocks {
        if block.kind != BlockKind::Text {
            continue;
        }
        let linked_rank = manifest
            .arrows
            .iter()
            .find(|arrow| arrow.from_uuid == block.uuid && ids.contains(&arrow.to_uuid))
            .and_then(|arrow| ranks.get(&arrow.to_uuid))
            .copied()
            .or_else(|| {
                manifest
                    .arrows
                    .iter()
                    .find(|arrow| arrow.to_uuid == block.uuid && ids.contains(&arrow.from_uuid))
                    .and_then(|arrow| ranks.get(&arrow.from_uuid))
                    .copied()
            });
        if let Some(rank) = linked_rank {
            ranks.insert(block.uuid, rank);
        }
    }

    let mut rows: HashMap<usize, Vec<Uuid>> = HashMap::new();
    for block in &visible_blocks {
        rows.entry(ranks[&block.uuid]).or_default().push(block.uuid);
    }
    for row in rows.values_mut() {
        row.sort_by(|left, right| {
            let left = manifest.block(left).expect("layout block id is valid");
            let right = manifest.block(right).expect("layout block id is valid");
            left.y
                .total_cmp(&right.y)
                .then_with(|| left.x.total_cmp(&right.x))
                .then_with(|| left.uuid.cmp(&right.uuid))
        });
    }
    let mut ordered_rows: Vec<(usize, Vec<Uuid>)> = rows.into_iter().collect();
    ordered_rows.sort_by_key(|(rank, _)| *rank);
    Ok(LinearLayout {
        ranks,
        rows: ordered_rows.into_iter().map(|(_, row)| row).collect(),
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinearLayout {
    pub ranks: HashMap<Uuid, usize>,
    pub rows: Vec<Vec<Uuid>>,
}

/// Convert a source title into a valid Starlark identifier.
pub fn sanitize_binding(title: &str) -> String {
    let mut output = String::new();
    let mut previous_underscore = false;
    for ch in title.chars().flat_map(char::to_lowercase) {
        if ch.is_ascii_alphanumeric() {
            output.push(ch);
            previous_underscore = false;
        } else if !previous_underscore && !output.is_empty() {
            output.push('_');
            previous_underscore = true;
        }
    }
    while output.ends_with('_') {
        output.pop();
    }
    if output.is_empty() {
        output.push_str("input");
    }
    if output.as_bytes()[0].is_ascii_digit() {
        output.insert_str(0, "input_");
    }
    if matches!(
        output.as_str(),
        "and"
            | "assert"
            | "break"
            | "continue"
            | "def"
            | "elif"
            | "else"
            | "for"
            | "if"
            | "in"
            | "lambda"
            | "load"
            | "not"
            | "or"
            | "pass"
            | "return"
            | "while"
            | "yield"
    ) {
        output.insert_str(0, "input_");
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(kind: BlockKind, role: BlockRole) -> BlockEntry {
        BlockEntry {
            id: None,
            uuid: Uuid::now_v7(),
            kind,
            role,
            title: "test".into(),
            head_sha256: "0".repeat(64).parse().unwrap(),
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 120.0,
            hidden: false,
        }
    }

    #[test]
    fn typed_edges_and_cycles_are_enforced() {
        let input = block(BlockKind::Table, BlockRole::Have);
        let code = block(BlockKind::Code, BlockRole::Transform);
        let middle = block(BlockKind::Table, BlockRole::Input);
        let second_code = block(BlockKind::Code, BlockRole::Transform);
        let output = block(BlockKind::Table, BlockRole::Derived);
        let note = block(BlockKind::Text, BlockRole::Note);
        let ids = [
            input.uuid,
            code.uuid,
            middle.uuid,
            second_code.uuid,
            output.uuid,
            note.uuid,
        ];
        let mut manifest = CanvasManifest::new("graph".into());
        manifest
            .blocks
            .extend([input, code, middle, second_code, output, note]);

        connect(&mut manifest, ids[0], ids[1], "Raw Orders").unwrap();
        connect(&mut manifest, ids[1], ids[2], "result").unwrap();
        connect(&mut manifest, ids[2], ids[3], "next").unwrap();
        assert!(matches!(
            connect(&mut manifest, ids[3], ids[0], "cycle"),
            Err(GraphError::Cycle)
        ));
        assert!(matches!(
            connect(&mut manifest, ids[0], ids[5], "invalid"),
            Err(GraphError::InvalidConnection { .. })
        ));
        assert_eq!(manifest.arrows[0].binding, "raw_orders");
    }

    #[test]
    fn linear_layout_places_outputs_after_code() {
        let input = block(BlockKind::Table, BlockRole::Have);
        let code = block(BlockKind::Code, BlockRole::Transform);
        let output = block(BlockKind::Table, BlockRole::Derived);
        let (a, b, c) = (input.uuid, code.uuid, output.uuid);
        let mut manifest = CanvasManifest::new("graph".into());
        manifest.blocks.extend([input, code, output]);
        connect(&mut manifest, a, b, "data").unwrap();
        connect(&mut manifest, b, c, "result").unwrap();

        let layout = linear_layout(&manifest).unwrap();
        assert_eq!(layout.ranks[&a], 0);
        assert!(layout.ranks[&b] < layout.ranks[&c]);
        assert_eq!(layout.rows.last().unwrap(), &vec![c]);
    }

    #[test]
    fn linear_layout_hides_hidden_nodes_and_groups_annotations() {
        let input = block(BlockKind::Table, BlockRole::Have);
        let code = block(BlockKind::Code, BlockRole::Transform);
        let note = block(BlockKind::Text, BlockRole::Note);
        let hidden = block(BlockKind::Table, BlockRole::Input);
        let (a, b, n, h) = (input.uuid, code.uuid, note.uuid, hidden.uuid);
        let mut manifest = CanvasManifest::new("graph".into());
        manifest.blocks.extend([input, code, note, hidden]);
        manifest.block_mut(&h).unwrap().hidden = true;
        connect(&mut manifest, a, b, "orders").unwrap();
        connect(&mut manifest, n, b, "annotation").unwrap();

        let layout = linear_layout(&manifest).unwrap();
        assert!(!layout.ranks.contains_key(&h));
        assert_eq!(layout.ranks[&n], layout.ranks[&b]);
    }

    #[test]
    fn binding_names_are_safe_identifiers() {
        assert_eq!(
            sanitize_binding("2025 Orders (Raw)"),
            "input_2025_orders_raw"
        );
        assert_eq!(sanitize_binding("assert"), "input_assert");
        assert_eq!(sanitize_binding("☃"), "input");
    }
}
