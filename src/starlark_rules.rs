//! Static rules for Code block Starlark, checked before anything runs.
//!
//! The Starlark language spec forbids recursion, but `starlark-rust` allows
//! it (bounded only by the call-stack limit). Transforms here are meant to
//! be plain, readable data pipelines, so any function that can reach itself
//! through the names it refers to is rejected with a pointer to its `def`.
//!
//! The check works per scope (the module, then each function body): every
//! `def` and every `name = ...` assignment becomes a node whose edges are
//! the free names it refers to. A cycle that passes through a function is
//! recursion. Names a function binds locally (parameters, assignments,
//! loop and comprehension variables) are not edges, so
//! `def total(rows): total = 0` is fine. A data-only cycle such as
//! `x = x + 1` is not recursion and is allowed.
//!
//! What this cannot see is a function passed to itself as a value at run
//! time; the evaluator's call-stack and tick limits still bound that.

use std::collections::{BTreeMap, BTreeSet};

use starlark::codemap::Span;
use starlark::syntax::AstModule;
use starlark::syntax::ast::{
    AssignTargetP, AstAssignTarget, AstExpr, AstNoPayload, AstStmt, ClauseP, DefP, ExprP, StmtP,
};

type Def = DefP<AstNoPayload>;

/// Reject any recursive or mutually recursive function in `module`.
pub fn check_no_recursion(module: &AstModule) -> Result<(), String> {
    check_scope(module, module.statement())
}

struct Binding {
    span: Span,
    is_function: bool,
    refs: BTreeSet<String>,
}

fn check_scope(module: &AstModule, body: &AstStmt) -> Result<(), String> {
    let mut bindings = BTreeMap::new();
    let mut nested = Vec::new();
    collect_bindings(body, &mut bindings, &mut nested);

    for (name, binding) in &bindings {
        if !binding.is_function {
            continue;
        }
        if let Some(path) = find_cycle(name, &bindings) {
            let detail = if path.len() == 2 {
                format!("`{name}` calls itself")
            } else {
                format!("{} call each other in a loop", quoted_path(&path))
            };
            return Err(format!(
                "{}: recursion is not allowed in Code blocks: {detail}. \
                 Use a `for` loop over the rows instead.",
                module.file_span(binding.span)
            ));
        }
    }

    for def in nested {
        check_scope(module, &def.body)?;
    }
    Ok(())
}

/// Record the bindings made directly in this scope. Nested `def` bodies are
/// their own scopes and are returned in `nested` instead of being entered.
fn collect_bindings<'a>(
    stmt: &'a AstStmt,
    bindings: &mut BTreeMap<String, Binding>,
    nested: &mut Vec<&'a Def>,
) {
    match &stmt.node {
        StmtP::Def(def) => {
            let entry = bindings
                .entry(def.name.node.ident.clone())
                .or_insert_with(|| Binding {
                    span: def.name.span,
                    is_function: true,
                    refs: BTreeSet::new(),
                });
            entry.is_function = true;
            entry.refs.extend(free_names_of_def(def));
            nested.push(def);
            return;
        }
        StmtP::Assign(assign) => add_assignment(&assign.lhs, &assign.rhs, bindings),
        StmtP::AssignModify(lhs, _, rhs) => add_assignment(lhs, rhs, bindings),
        _ => {}
    }
    stmt.node
        .visit_stmt(|child| collect_bindings(child, bindings, nested));
}

fn add_assignment(
    target: &AstAssignTarget,
    value: &AstExpr,
    bindings: &mut BTreeMap<String, Binding>,
) {
    let mut names = BTreeSet::new();
    bind_target(target, &mut names);
    let refs = free_names_of_expr(value);
    let is_function = contains_lambda(value);
    for name in names {
        let entry = bindings.entry(name).or_insert_with(|| Binding {
            span: target.span,
            is_function,
            refs: BTreeSet::new(),
        });
        entry.is_function |= is_function;
        entry.refs.extend(refs.iter().cloned());
    }
}

/// Names a function body refers to but does not bind itself.
fn free_names_of_def(def: &Def) -> BTreeSet<String> {
    let mut used = BTreeSet::new();
    let mut bound = BTreeSet::new();
    for param in &def.params {
        if let Some(ident) = param.node.ident() {
            bound.insert(ident.node.ident.clone());
        }
        param
            .node
            .visit_expr(|expr| scan_expr(expr, &mut used, &mut bound));
    }
    bind_statements(&def.body, &mut bound);
    def.body
        .node
        .visit_expr(|expr| scan_expr(expr, &mut used, &mut bound));
    used.difference(&bound).cloned().collect()
}

fn free_names_of_expr(expr: &AstExpr) -> BTreeSet<String> {
    let mut used = BTreeSet::new();
    let mut bound = BTreeSet::new();
    scan_expr(expr, &mut used, &mut bound);
    used.difference(&bound).cloned().collect()
}

/// Collect every name bound by a statement tree. Names bound in nested
/// functions count too: that over-approximates locals, which can only hide
/// a cycle, never invent one.
fn bind_statements(stmt: &AstStmt, bound: &mut BTreeSet<String>) {
    match &stmt.node {
        StmtP::Def(def) => {
            bound.insert(def.name.node.ident.clone());
            for param in &def.params {
                if let Some(ident) = param.node.ident() {
                    bound.insert(ident.node.ident.clone());
                }
            }
        }
        StmtP::Assign(assign) => bind_target(&assign.lhs, bound),
        StmtP::AssignModify(lhs, _, _) => bind_target(lhs, bound),
        StmtP::For(for_stmt) => bind_target(&for_stmt.var, bound),
        _ => {}
    }
    stmt.node.visit_stmt(|child| bind_statements(child, bound));
}

fn scan_expr(expr: &AstExpr, used: &mut BTreeSet<String>, bound: &mut BTreeSet<String>) {
    match &expr.node {
        ExprP::Identifier(ident) => {
            used.insert(ident.node.ident.clone());
        }
        ExprP::Lambda(lambda) => {
            for param in &lambda.params {
                if let Some(ident) = param.node.ident() {
                    bound.insert(ident.node.ident.clone());
                }
            }
        }
        ExprP::ListComprehension(_, first, clauses)
        | ExprP::DictComprehension(_, first, clauses) => {
            bind_target(&first.var, bound);
            for clause in clauses {
                if let ClauseP::For(for_clause) = clause {
                    bind_target(&for_clause.var, bound);
                }
            }
        }
        _ => {}
    }
    expr.node.visit_expr(|child| scan_expr(child, used, bound));
}

fn bind_target(target: &AstAssignTarget, bound: &mut BTreeSet<String>) {
    match &target.node {
        AssignTargetP::Identifier(ident) => {
            bound.insert(ident.node.ident.clone());
        }
        AssignTargetP::Tuple(items) => items.iter().for_each(|item| bind_target(item, bound)),
        AssignTargetP::Index(_) | AssignTargetP::Dot(..) => {}
    }
}

fn contains_lambda(expr: &AstExpr) -> bool {
    if matches!(expr.node, ExprP::Lambda(_)) {
        return true;
    }
    let mut found = false;
    expr.node
        .visit_expr(|child| found |= contains_lambda(child));
    found
}

/// Depth-first search for a path of references that leads back to `start`.
fn find_cycle(start: &str, bindings: &BTreeMap<String, Binding>) -> Option<Vec<String>> {
    fn visit(
        current: &str,
        start: &str,
        bindings: &BTreeMap<String, Binding>,
        path: &mut Vec<String>,
        seen: &mut BTreeSet<String>,
    ) -> bool {
        let Some(binding) = bindings.get(current) else {
            return false;
        };
        for next in &binding.refs {
            if next == start {
                path.push(next.clone());
                return true;
            }
            if bindings.contains_key(next) && seen.insert(next.clone()) {
                path.push(next.clone());
                if visit(next, start, bindings, path, seen) {
                    return true;
                }
                path.pop();
            }
        }
        false
    }

    let mut path = vec![start.to_owned()];
    let mut seen = BTreeSet::new();
    visit(start, start, bindings, &mut path, &mut seen).then_some(path)
}

fn quoted_path(path: &[String]) -> String {
    path.iter()
        .map(|name| format!("`{name}`"))
        .collect::<Vec<_>>()
        .join(" -> ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use starlark::syntax::Dialect;

    fn check(source: &str) -> Result<(), String> {
        let module = AstModule::parse("transform.star", source.to_owned(), &Dialect::Standard)
            .map_err(|error| error.to_string())?;
        check_no_recursion(&module)
    }

    #[test]
    fn direct_recursion_is_rejected_at_its_def() {
        let error = check(
            "def countdown(n):\n    if n == 0:\n        return []\n    return [n] + countdown(n - 1)\n",
        )
        .unwrap_err();
        assert!(error.contains("transform.star:1:"), "{error}");
        assert!(error.contains("`countdown` calls itself"), "{error}");
    }

    #[test]
    fn mutual_recursion_is_rejected() {
        let error = check(
            "def is_even(n):\n    return True if n == 0 else is_odd(n - 1)\n\
             def is_odd(n):\n    return False if n == 0 else is_even(n - 1)\n",
        )
        .unwrap_err();
        assert!(
            error.contains("`is_even` -> `is_odd` -> `is_even`"),
            "{error}"
        );
    }

    #[test]
    fn recursive_lambdas_and_nested_defs_are_rejected() {
        assert!(check("fact = lambda n: 1 if n < 2 else n * fact(n - 1)\n").is_err());
        assert!(
            check(
                "def transform(inputs):\n    def walk(n):\n        return walk(n - 1)\n    return walk(3)\n"
            )
            .is_err()
        );
        assert!(
            check("def outer():\n    def inner():\n        return outer()\n    return inner()\n")
                .is_err()
        );
    }

    #[test]
    fn plain_pipelines_and_local_shadowing_are_allowed() {
        check(
            "def line_total(row):\n    return row[\"qty\"] * row[\"price\"]\n\n\
             def total(rows):\n    total = 0\n    for row in rows:\n        total = total + line_total(row)\n    return total\n\n\
             def transform(inputs):\n    rows = sorted(inputs.orders.rows, key = lambda row: row[\"qty\"])\n    \
             doubled = [row for row in rows if row[\"qty\"] > 1]\n    \
             return table(columns = [\"total\"], rows = [[total(doubled)]])\n",
        )
        .unwrap();
    }
}
