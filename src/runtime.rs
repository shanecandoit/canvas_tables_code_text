//! Hermetic Starlark evaluation on background workers with content-keyed memoization.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value as JsonValue;
use starlark::environment::{GlobalsBuilder, LibraryExtension, Module};
use starlark::eval::Evaluator;
use starlark::syntax::{AstModule, Dialect};
use uuid::Uuid;

use crate::canonical::{Sha256Hash, content_hash};
use crate::cas::{BlockKind, BlockPayload, Cas, CasObject, TableCell};

/// The output name of a transform that returns a single table.
pub const RESULT_BINDING: &str = "result";
const MAX_TICKS: u64 = 500_000;
const MAX_HEAP_BYTES: usize = 64 * 1024 * 1024;
/// Transforms are flat pipelines (recursion is rejected before evaluation),
/// so a shallow stack is plenty and bounds anything the static check misses.
const MAX_CALL_DEPTH: usize = 64;
/// Standard Starlark without `load()`: a Code block sees only its inputs.
const DIALECT: Dialect = Dialect {
    enable_load: false,
    ..Dialect::Standard
};

#[derive(Clone, Debug)]
#[repr(C)]
pub struct InputTable {
    pub payload: BlockPayload,
    pub sha256: Sha256Hash,
}

impl InputTable {
    pub fn new(payload: BlockPayload) -> Result<Self, String> {
        if !matches!(payload, BlockPayload::Table { .. }) {
            return Err("Starlark inputs must be table payloads".into());
        }
        let sha256 = content_hash(&payload).map_err(|error| error.to_string())?;
        Ok(Self { payload, sha256 })
    }
}

#[derive(Clone, Debug)]
#[repr(C)]
pub struct OutputTarget {
    pub uuid: Uuid,
    pub parent_sha256: Option<Sha256Hash>,
}

#[derive(Clone, Debug)]
#[repr(C)]
pub struct ExecutionJob {
    pub code_sha256: Sha256Hash,
    pub inputs: BTreeMap<String, InputTable>,
    /// Output binding to the target block whose immutable head will advance.
    pub targets: BTreeMap<String, OutputTarget>,
    pub source: String,
}

impl ExecutionJob {
    pub fn new(
        source: String,
        inputs: BTreeMap<String, InputTable>,
        targets: BTreeMap<String, OutputTarget>,
    ) -> Result<Self, String> {
        let code_sha256 = content_hash(&BlockPayload::Code {
            entry: "transform".into(),
            source: source.clone(),
        })
        .map_err(|error| error.to_string())?;
        Ok(Self {
            source,
            code_sha256,
            inputs,
            targets,
        })
    }

    pub fn cache_key(&self) -> Result<Sha256Hash, String> {
        let sorted_inputs: Vec<(&str, &Sha256Hash)> = self
            .inputs
            .iter()
            .map(|(binding, input)| (binding.as_str(), &input.sha256))
            .collect();
        content_hash(&(self.code_sha256.as_hex(), sorted_inputs)).map_err(|error| error.to_string())
    }
}

#[derive(Clone, Debug)]
#[repr(C)]
pub struct CommittedOutput {
    pub uuid: Uuid,
    pub sha256: Sha256Hash,
    pub parent_sha256: Option<Sha256Hash>,
    pub payload: BlockPayload,
}

#[derive(Clone, Debug)]
#[repr(C)]
pub struct ExecutionOutcome {
    pub request_id: u64,
    pub cache_key: Option<Sha256Hash>,
    pub cache_hit: bool,
    /// Time spent evaluating; zero for cache hits and failed preparation.
    pub elapsed: Duration,
    pub outputs: BTreeMap<String, CommittedOutput>,
    pub error: Option<String>,
}

/// Builds a job on the worker thread, so reading inputs from storage and
/// hashing them never happens on the UI thread.
type PrepareJob = Box<dyn FnOnce() -> Result<ExecutionJob, String> + Send>;

struct QueuedJob {
    request_id: u64,
    prepare: PrepareJob,
}

type TargetedPayload = (String, OutputTarget, BlockPayload);

/// A bounded set of background evaluators. No filesystem, network, clock,
/// or random globals are passed to Starlark; each job also gets tick and heap limits.
#[repr(C)]
pub struct StarlarkWorker {
    jobs: mpsc::Sender<QueuedJob>,
    results: mpsc::Receiver<ExecutionOutcome>,
    next_request_id: AtomicU64,
}

impl StarlarkWorker {
    pub fn new(cas: Arc<Cas>, worker_count: usize) -> Self {
        let (job_tx, job_rx) = mpsc::channel::<QueuedJob>();
        let (result_tx, result_rx) = mpsc::channel::<ExecutionOutcome>();
        let shared_rx = Arc::new(Mutex::new(job_rx));
        let cache = Arc::new(Mutex::new(HashMap::<
            Sha256Hash,
            BTreeMap<String, BlockPayload>,
        >::new()));
        for index in 0..worker_count.clamp(1, 4) {
            let rx = Arc::clone(&shared_rx);
            let tx = result_tx.clone();
            let worker_cas = Arc::clone(&cas);
            let worker_cache = Arc::clone(&cache);
            thread::Builder::new()
                .name(format!("starlark-worker-{index}"))
                .spawn(move || {
                    loop {
                        let queued = match rx.lock() {
                            Ok(receiver) => receiver.recv(),
                            Err(_) => return,
                        };
                        let Ok(QueuedJob {
                            request_id,
                            prepare,
                        }) = queued
                        else {
                            return;
                        };
                        let outcome = match prepare() {
                            Ok(job) => run_job(request_id, job, &worker_cas, &worker_cache),
                            Err(error) => failed(request_id, None, error),
                        };
                        if tx.send(outcome).is_err() {
                            return;
                        }
                    }
                })
                .expect("could not start Starlark worker thread");
        }
        Self {
            jobs: job_tx,
            results: result_rx,
            next_request_id: AtomicU64::new(1),
        }
    }

    pub fn submit(&self, job: ExecutionJob) -> Result<u64, mpsc::SendError<()>> {
        self.submit_with(move || Ok(job))
    }

    /// Queue a job that is assembled on the worker thread. A preparation
    /// error comes back as an `ExecutionOutcome` like any other failure.
    pub fn submit_with(
        &self,
        prepare: impl FnOnce() -> Result<ExecutionJob, String> + Send + 'static,
    ) -> Result<u64, mpsc::SendError<()>> {
        let request_id = self.next_request_id.fetch_add(1, Ordering::Relaxed);
        self.jobs
            .send(QueuedJob {
                request_id,
                prepare: Box::new(prepare),
            })
            .map_err(|_| mpsc::SendError(()))?;
        Ok(request_id)
    }

    pub fn try_recv(&self) -> Result<Option<ExecutionOutcome>, mpsc::TryRecvError> {
        match self.results.try_recv() {
            Ok(outcome) => Ok(Some(outcome)),
            Err(mpsc::TryRecvError::Empty) => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub fn recv_timeout(
        &self,
        timeout: std::time::Duration,
    ) -> Result<ExecutionOutcome, mpsc::RecvTimeoutError> {
        self.results.recv_timeout(timeout)
    }
}

fn run_job(
    request_id: u64,
    job: ExecutionJob,
    cas: &Cas,
    cache: &Mutex<HashMap<Sha256Hash, BTreeMap<String, BlockPayload>>>,
) -> ExecutionOutcome {
    let cache_key = match job.cache_key() {
        Ok(key) => key,
        Err(error) => {
            return failed(request_id, None, error);
        }
    };
    let cached = cache
        .lock()
        .ok()
        .and_then(|guard| guard.get(&cache_key).cloned());
    let started = Instant::now();
    let (payloads, cache_hit) = match cached {
        Some(payloads) => (payloads, true),
        None => match evaluate_job(&job) {
            Ok(payloads) => {
                if let Ok(mut guard) = cache.lock() {
                    guard.insert(cache_key.clone(), payloads.clone());
                }
                (payloads, false)
            }
            Err(error) => {
                let mut outcome = failed(request_id, Some(cache_key), error);
                outcome.elapsed = started.elapsed();
                return outcome;
            }
        },
    };
    let elapsed = if cache_hit {
        Duration::ZERO
    } else {
        started.elapsed()
    };

    let mut outputs = BTreeMap::new();
    for (binding, target, payload) in assign_targets(payloads, &job.targets) {
        let sha256 = match content_hash(&payload) {
            Ok(hash) => hash,
            Err(error) => return failed(request_id, Some(cache_key), error.to_string()),
        };
        let object = CasObject {
            schema_version: 1,
            uuid: target.uuid,
            sha256: sha256.clone(),
            parent_sha256: target.parent_sha256.clone(),
            kind: BlockKind::Table,
            created_at: chrono::Utc::now().to_rfc3339(),
            payload: payload.clone(),
        };
        if let Err(error) = cas.write(object) {
            return failed(request_id, Some(cache_key), error.to_string());
        }
        outputs.insert(
            binding,
            CommittedOutput {
                uuid: target.uuid,
                sha256,
                parent_sha256: target.parent_sha256,
                payload,
            },
        );
    }
    ExecutionOutcome {
        request_id,
        cache_key: Some(cache_key),
        cache_hit,
        elapsed,
        outputs,
        error: None,
    }
}

fn failed(request_id: u64, cache_key: Option<Sha256Hash>, error: String) -> ExecutionOutcome {
    ExecutionOutcome {
        request_id,
        cache_key,
        cache_hit: false,
        elapsed: Duration::ZERO,
        outputs: BTreeMap::new(),
        error: Some(error),
    }
}

/// Pair each returned table with the output block of the same binding. A
/// binding without a block yet gets a fresh identity with no parent; the
/// Lua document places a block for it. Connected outputs the transform did
/// not return are left alone, and Lua tells the user about them.
fn assign_targets(
    payloads: BTreeMap<String, BlockPayload>,
    targets: &BTreeMap<String, OutputTarget>,
) -> Vec<TargetedPayload> {
    payloads
        .into_iter()
        .map(|(binding, payload)| {
            let target = targets
                .get(&binding)
                .cloned()
                .unwrap_or_else(|| OutputTarget {
                    uuid: Uuid::now_v7(),
                    parent_sha256: None,
                });
            (binding, target, payload)
        })
        .collect()
}

fn evaluate_job(job: &ExecutionJob) -> Result<BTreeMap<String, BlockPayload>, String> {
    // Parse and check the user's source on its own first, so syntax errors
    // and rule violations point at the lines shown in the Code block.
    let user_ast = AstModule::parse("transform.star", job.source.clone(), &DIALECT)
        .map_err(|error| error.to_string())?;
    crate::starlark_rules::check_no_recursion(&user_ast)?;

    let program = build_program(job)?;
    let ast =
        AstModule::parse("transform.star", program, &DIALECT).map_err(|error| error.to_string())?;
    let mut globals_builder = GlobalsBuilder::standard();
    LibraryExtension::StructType.add(&mut globals_builder);
    LibraryExtension::Map.add(&mut globals_builder);
    LibraryExtension::Filter.add(&mut globals_builder);
    let globals = globals_builder.build();
    let result_json = Module::with_temp_heap(|module| -> anyhow::Result<String> {
        let mut evaluator = Evaluator::new(&module);
        evaluator.set_max_tick_count(MAX_TICKS)?;
        evaluator.set_max_heap_size(MAX_HEAP_BYTES)?;
        evaluator.set_max_callstack_size(MAX_CALL_DEPTH)?;
        evaluator
            .eval_module(ast, &globals)
            .map_err(|error| anyhow::anyhow!(error.to_string()))?;
        // Call `transform` directly so tracebacks start in the user's code
        // rather than at a generated call site.
        let transform = module
            .get("transform")
            .ok_or_else(|| anyhow::anyhow!("a Code block must define `def transform(inputs):`"))?;
        let inputs = module
            .get("inputs")
            .ok_or_else(|| anyhow::anyhow!("the canvas prelude did not define `inputs`"))?;
        let result = evaluator
            .eval_function(transform, &[inputs], &[])
            .map_err(|error| anyhow::anyhow!(error.to_string()))?;
        result
            .to_json()
            .map_err(|error| anyhow::anyhow!(error.to_string()))
    })
    .map_err(|error| error.to_string())?;
    let value: JsonValue = serde_json::from_str(&result_json).map_err(|error| error.to_string())?;
    parse_outputs(value)
}

fn build_program(job: &ExecutionJob) -> Result<String, String> {
    let mut input_fields = Vec::new();
    let mut row_count_defs = String::new();
    let mut seen = std::collections::HashSet::new();
    for (index, (binding, input)) in job.inputs.iter().enumerate() {
        let identifier = crate::graph::sanitize_binding(binding);
        if !seen.insert(identifier.clone()) {
            return Err(format!(
                "input binding collision after normalization: '{identifier}'"
            ));
        }
        let BlockPayload::Table { columns, rows } = &input.payload else {
            return Err(format!("input '{binding}' is not a table"));
        };
        let column_expr = starlark_list(
            columns
                .iter()
                .map(|column| starlark_string(&column.name))
                .collect::<Result<Vec<_>, _>>()?,
        );
        let row_exprs = rows
            .iter()
            .map(|row| {
                let mut fields = Vec::new();
                for (column, cell) in columns.iter().zip(row) {
                    fields.push(format!(
                        "{}: {}",
                        starlark_string(&column.name)?,
                        cell_expr(cell)?
                    ));
                }
                Ok(format!("{{{}}}", fields.join(", ")))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let row_fn = format!("__canvas_row_count_{index}");
        row_count_defs.push_str(&format!("def {row_fn}():\n    return {}\n", rows.len()));
        input_fields.push(format!(
            "{identifier}=struct(columns={column_expr}, rows={}, row_count={row_fn})",
            starlark_list(row_exprs)
        ));
    }

    if !defines_transform(&job.source) {
        return Err("a Code block must define `def transform(inputs):`".into());
    }

    // The user's source comes first so evaluation errors report the same
    // line numbers the user sees in the Code block. Function bodies resolve
    // `table` when they are called, after the prelude below has run.
    let mut program = job.source.trim_end().to_owned();
    program.push_str("\n\n# --- canvas prelude ---\n");
    program
        .push_str("def table(columns, rows):\n    return {\"columns\": columns, \"rows\": rows}\n");
    program.push_str(&row_count_defs);
    program.push_str("inputs = struct(");
    program.push_str(&input_fields.join(", "));
    program.push_str(")\n");
    Ok(program)
}

fn defines_transform(source: &str) -> bool {
    source.lines().any(|line| {
        line.strip_prefix("def")
            .map(str::trim_start)
            .is_some_and(|rest| {
                rest.starts_with("transform") && rest[9..].trim_start().starts_with('(')
            })
    })
}

fn starlark_list(values: Vec<String>) -> String {
    format!("[{}]", values.join(", "))
}

fn starlark_string(value: &str) -> Result<String, String> {
    serde_json::to_string(value).map_err(|error| error.to_string())
}

fn cell_expr(cell: &TableCell) -> Result<String, String> {
    match cell {
        TableCell::Null => Ok("None".into()),
        TableCell::Bool(value) => Ok(if *value { "True" } else { "False" }.into()),
        TableCell::Int(value) => Ok(value.to_string()),
        // Debug keeps the decimal point on whole floats ("50.0"), so a float
        // column stays a float column when read back in Starlark.
        TableCell::Float(value) if value.is_finite() => Ok(format!("{value:?}")),
        TableCell::Float(_) => Err("non-finite values cannot be passed into Starlark".into()),
        TableCell::String(value) => starlark_string(value),
    }
}

fn parse_outputs(value: JsonValue) -> Result<BTreeMap<String, BlockPayload>, String> {
    let mut outputs = BTreeMap::new();
    if is_table_value(&value) {
        outputs.insert(RESULT_BINDING.into(), parse_table(value)?);
    } else {
        let object = value.as_object().ok_or_else(|| {
            "transform must return a table or a mapping of output tables".to_owned()
        })?;
        for (binding, table) in object {
            if !is_table_value(table) {
                return Err(format!("output '{binding}' is not a table"));
            }
            outputs.insert(binding.clone(), parse_table(table.clone())?);
        }
    }
    if outputs.is_empty() {
        return Err("transform returned no output tables".into());
    }
    Ok(outputs)
}

fn is_table_value(value: &JsonValue) -> bool {
    value
        .as_object()
        .is_some_and(|object| object.contains_key("columns") && object.contains_key("rows"))
}

fn parse_table(value: JsonValue) -> Result<BlockPayload, String> {
    let mut object = value
        .as_object()
        .cloned()
        .ok_or_else(|| "table result must be a mapping".to_owned())?;
    let column_values = object
        .remove("columns")
        .and_then(|value| value.as_array().cloned())
        .ok_or_else(|| "table result needs a columns list".to_owned())?;
    let row_values = object
        .remove("rows")
        .and_then(|value| value.as_array().cloned())
        .ok_or_else(|| "table result needs a rows list".to_owned())?;
    let names: Vec<String> = column_values
        .iter()
        .map(|column| {
            column
                .as_str()
                .map(str::to_owned)
                .or_else(|| {
                    column
                        .get("name")
                        .and_then(JsonValue::as_str)
                        .map(str::to_owned)
                })
                .ok_or_else(|| "column entries must be strings or have a string 'name'".to_owned())
        })
        .collect::<Result<_, _>>()?;
    let rows: Vec<Vec<TableCell>> = row_values
        .into_iter()
        .map(|row| match row {
            JsonValue::Array(values) => values
                .into_iter()
                .map(json_cell)
                .collect::<Result<Vec<_>, _>>(),
            JsonValue::Object(values) => names
                .iter()
                .map(|name| {
                    values
                        .get(name)
                        .cloned()
                        .map_or(Ok(TableCell::Null), json_cell)
                })
                .collect::<Result<Vec<_>, _>>(),
            _ => Err("table rows must be lists or mappings".into()),
        })
        .collect::<Result<_, _>>()?;
    // Same typing rules as tables typed in by users, so equal tables hash equal.
    crate::content::table_payload_from_cells(names, rows)
}

fn json_cell(value: JsonValue) -> Result<TableCell, String> {
    match value {
        JsonValue::Null => Ok(TableCell::Null),
        JsonValue::Bool(value) => Ok(TableCell::Bool(value)),
        JsonValue::Number(value) => {
            if let Some(integer) = value.as_i64() {
                Ok(TableCell::Int(integer))
            } else {
                value
                    .as_f64()
                    .filter(|number| number.is_finite())
                    .map(TableCell::Float)
                    .ok_or_else(|| "invalid numeric table cell".into())
            }
        }
        JsonValue::String(value) => Ok(TableCell::String(value)),
        _ => Err("table cells must be scalar values".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cas::{TableColumn, TableType};

    fn simple_input() -> InputTable {
        InputTable::new(BlockPayload::Table {
            columns: vec![TableColumn {
                name: "qty".into(),
                col_type: TableType::Int,
            }],
            rows: vec![vec![TableCell::Int(2)], vec![TableCell::Int(3)]],
        })
        .unwrap()
    }

    #[test]
    fn evaluates_transform_with_dot_inputs_and_row_count() {
        let mut inputs = BTreeMap::new();
        inputs.insert("orders".into(), simple_input());
        let mut targets = BTreeMap::new();
        targets.insert(
            "result".into(),
            OutputTarget {
                uuid: Uuid::now_v7(),
                parent_sha256: None,
            },
        );
        let job = ExecutionJob::new(
            "def transform(inputs):\n    rows = []\n    for row in inputs.orders.rows:\n        rows.append([row[\"qty\"] * 2])\n    return table(columns=[\"double\", \"source_rows\"], rows=[[row[0], inputs.orders.row_count()] for row in rows])".into(),
            inputs,
            targets,
        )
        .unwrap();
        let output = evaluate_job(&job).unwrap();
        let BlockPayload::Table { rows, .. } = &output[RESULT_BINDING] else {
            panic!("expected output table");
        };
        assert_eq!(
            rows,
            &vec![
                vec![TableCell::Int(4), TableCell::Int(2)],
                vec![TableCell::Int(6), TableCell::Int(2)],
            ]
        );
    }

    fn job_with_source(source: &str) -> ExecutionJob {
        let mut inputs = BTreeMap::new();
        inputs.insert("orders".into(), simple_input());
        ExecutionJob::new(source.into(), inputs, BTreeMap::new()).unwrap()
    }

    #[test]
    fn evaluation_errors_report_the_users_line_numbers() {
        let job = job_with_source(
            "def transform(inputs):\n    total = 0\n    return table(columns=[\"x\"], rows=[[missing_name]])",
        );
        let error = evaluate_job(&job).unwrap_err();
        assert!(error.contains("missing_name"), "{error}");
        assert!(error.contains("transform.star:3:"), "{error}");
    }

    #[test]
    fn runtime_errors_inside_transform_point_at_the_failing_line() {
        let job = job_with_source(
            "def transform(inputs):\n    rows = inputs.orders.rows\n    bad = rows[0][\"qty\"] + \"text\"\n    return table(columns=[], rows=[])",
        );
        let error = evaluate_job(&job).unwrap_err();
        assert!(error.contains("transform.star:3:"), "{error}");
    }

    #[test]
    fn recursion_load_and_while_are_rejected_before_running() {
        let recursive = job_with_source(
            "def transform(inputs):\n    return table(columns=[], rows=[])\n\ndef loop(n):\n    return loop(n)",
        );
        let error = evaluate_job(&recursive).unwrap_err();
        assert!(error.contains("recursion is not allowed"), "{error}");
        assert!(error.contains("transform.star:4:"), "{error}");

        let loads = job_with_source(
            "load(\"other.star\", \"helper\")\ndef transform(inputs):\n    return table(columns=[], rows=[])",
        );
        assert!(evaluate_job(&loads).is_err());

        let while_loop = job_with_source(
            "def transform(inputs):\n    while True:\n        pass\n    return table(columns=[], rows=[])",
        );
        assert!(evaluate_job(&while_loop).is_err());
    }

    #[test]
    fn source_without_transform_is_rejected_with_a_clear_message() {
        let job = job_with_source("def transformer(inputs):\n    return None");
        let error = evaluate_job(&job).unwrap_err();
        assert!(error.contains("def transform(inputs)"), "{error}");
    }

    #[test]
    fn returned_tables_without_an_output_block_get_fresh_identities() {
        let mut job = job_with_source(
            "def transform(inputs):\n    rows = inputs.orders.rows\n    return {\n        \"large\": table(columns=[\"qty\"], rows=[[r[\"qty\"]] for r in rows if r[\"qty\"] > 2]),\n        \"small\": table(columns=[\"qty\"], rows=[[r[\"qty\"]] for r in rows if r[\"qty\"] <= 2]),\n    }",
        );
        let existing = Uuid::now_v7();
        job.targets.insert(
            "large".into(),
            OutputTarget {
                uuid: existing,
                parent_sha256: None,
            },
        );
        let assigned = assign_targets(evaluate_job(&job).unwrap(), &job.targets);
        let bindings: Vec<&str> = assigned.iter().map(|(name, ..)| name.as_str()).collect();
        assert_eq!(bindings, ["large", "small"]);
        assert_eq!(assigned[0].1.uuid, existing);
        assert_ne!(assigned[1].1.uuid, existing);
        assert!(assigned[1].1.parent_sha256.is_none());
    }

    #[test]
    fn execution_key_tracks_sorted_input_hashes() {
        let mut inputs = BTreeMap::new();
        inputs.insert("orders".into(), simple_input());
        let first = ExecutionJob::new(
            "def transform(inputs):\n    return table([], [])".into(),
            inputs.clone(),
            BTreeMap::new(),
        )
        .unwrap();
        let second = ExecutionJob::new(
            "def transform(inputs):\n    return table([], [])".into(),
            inputs,
            BTreeMap::new(),
        )
        .unwrap();
        assert_eq!(first.cache_key().unwrap(), second.cache_key().unwrap());
    }

    #[test]
    fn build_program_rejects_normalized_binding_collisions() {
        let mut inputs = BTreeMap::new();
        inputs.insert("Raw Orders".into(), simple_input());
        inputs.insert("raw-orders".into(), simple_input());
        let job = ExecutionJob::new(
            "def transform(inputs):\n    return table([], [])".into(),
            inputs,
            BTreeMap::new(),
        )
        .unwrap();
        assert!(build_program(&job).unwrap_err().contains("collision"));
    }

    #[test]
    fn background_worker_commits_outputs_and_reuses_execution_cache() {
        let root = std::env::temp_dir().join(format!("canvas-cas-test-{}", Uuid::now_v7()));
        let cas = Arc::new(Cas::new(&root).unwrap());
        let worker = StarlarkWorker::new(Arc::clone(&cas), 1);
        let mut inputs = BTreeMap::new();
        inputs.insert("orders".into(), simple_input());
        let output_uuid = Uuid::now_v7();
        let mut targets = BTreeMap::new();
        targets.insert(
            "result".into(),
            OutputTarget {
                uuid: output_uuid,
                parent_sha256: None,
            },
        );
        let job = ExecutionJob::new(
            "def transform(inputs):\n    return table(columns=[\"qty\"], rows=[[row[\"qty\"] * 3] for row in inputs.orders.rows])".into(),
            inputs,
            targets,
        )
        .unwrap();

        worker.submit(job.clone()).unwrap();
        let first = worker
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        assert_eq!(first.error, None);
        assert!(!first.cache_hit);
        let first_output = &first.outputs["result"];
        assert_eq!(first_output.uuid, output_uuid);
        assert_eq!(
            cas.read(&first_output.sha256).unwrap().payload,
            first_output.payload
        );

        worker.submit(job).unwrap();
        let second = worker
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        assert_eq!(second.error, None);
        assert!(second.cache_hit);
        assert_eq!(second.outputs["result"].sha256, first_output.sha256);

        let object_path = cas.path(&first_output.sha256);
        drop(worker);
        drop(cas);
        if let Ok(metadata) = std::fs::metadata(&object_path) {
            let mut permissions = metadata.permissions();
            #[cfg(windows)]
            {
                // Windows deletion honors a file's read-only flag.
                #[allow(clippy::permissions_set_readonly_false)]
                permissions.set_readonly(false);
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                permissions.set_mode(0o600);
            }
            let _ = std::fs::set_permissions(&object_path, permissions);
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}
