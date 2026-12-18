//! An independent verifier: computes a job's answer again, and signs what came
//! of it (technical level T2).
//!
//! ```text
//! mbongo_verifier identity --key-file <file>
//! mbongo_verifier environment --engine-dir <dir> --model <file> --family <f>
//!                 --revision <r> --format <f> --instruction-profile <p>
//!                 --runner-file <file>... [--with-schema <name>=<value>]... [--probabilities <format>] [-- <argument>...]
//! mbongo_verifier serve --config <file> <--dev | --genesis <file>>
//! mbongo_verifier request <--verifier-url <url> | --gateway <url> --gateway-key-file <file>>
//!                 --verifier <address> --key-file <file>
//!                 [--rpc-url …] [--rest-url …] <--dev | --genesis <file>>
//! ```
//!
//! `serve` measures its own engine, model and runner before it starts, and
//! refuses to start if they are not what its environment file says. It knows no engine: it
//! starts the command it is given, and runs jobs through `mbongo-runner:v1`.
//!
//! `request` reads the evidence from standard input, so that no question is
//! written to a file, and prints the report once checked. It exits 0 for a
//! report, **whatever its outcome**, and 3 when there is none.
//!
//! `--gateway` goes through a gateway that only relays: it sees neither the
//! question, nor the answer, nor the report.
//!
//! Loopback only. Guide: `docs/integration/VERIFY_ANSWERS.md`.

use std::io::Read;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use clap::{Parser, Subcommand};
use mbongo_compute::chain::RpcChainClient;
use mbongo_compute::job::{
    JobSource, ResolvedJob, RunOutput, RuntimeAdapter, RuntimeFailed, RuntimeIdentity,
};
use mbongo_compute::mvp::client::{load_key_file, parse_hex32, random_bytes};
use mbongo_compute::network::NetworkArgs;
use mbongo_compute::private_transport::{self, Gateway, Role};
use mbongo_compute::provider::access::Consumers;
use mbongo_compute::provider::runner::{RunnerConfig, SubprocessRuntime};
use mbongo_compute::replay::assess::{Evidence, JobShelf, Local, Verifier};
use mbongo_compute::replay::backend::suitable;
use mbongo_compute::replay::environment::{
    file_sha256, files_digest, named_files_digest, Component, Engine, Model, ReplayEnvironment,
    Request, Runner, ENVIRONMENT_SCHEMA,
};
use mbongo_compute::replay::service::{
    request_report, request_report_at, VerifierService, REPORT_TIMEOUT,
};
use mbongo_core::{Address, ChainId};
use serde::Deserialize;

/// Largest evidence read from standard input.
const MAX_EVIDENCE_BYTES: u64 = 512 * 1024;

#[derive(Parser)]
#[command(
    name = "mbongo_verifier",
    about = "Computes a job's answer again, and signs the verdict"
)]
struct Cli {
    #[command(subcommand)]
    command: Action,
}

#[derive(Subcommand)]
enum Action {
    /// Print the address of a key.
    Identity {
        #[arg(long)]
        key_file: PathBuf,
    },
    /// Measure an engine, a model and a runner, and print their environment.
    Environment {
        #[arg(long)]
        engine_dir: PathBuf,
        /// The model's file, or its directory. Its tokenizer and chat template
        /// must be inside it.
        #[arg(long)]
        model: PathBuf,
        #[arg(long)]
        family: String,
        #[arg(long)]
        revision: String,
        #[arg(long)]
        format: String,
        #[arg(long)]
        instruction_profile: String,
        /// A file of the `mbongo-runner:v1` runner. Once for each.
        #[arg(long = "runner-file", required = true)]
        runner_files: Vec<PathBuf>,
        /// What the runner adds to a request with a schema, for this engine.
        #[arg(long, value_parser = name_and_value)]
        with_schema: Vec<(String, String)>,
        /// The format of its token probabilities, if the engine was shown to
        /// give the same ones each time.
        #[arg(long)]
        probabilities: Option<String>,
        /// The engine's arguments that can change an answer.
        #[arg(last = true)]
        arguments: Vec<String>,
    },
    /// Serve listed accounts, on loopback.
    Serve {
        #[arg(long)]
        config: PathBuf,
        #[command(flatten)]
        network: NetworkArgs,
    },
    /// Ask a verifier about the evidence on standard input.
    Request {
        #[arg(long, required_unless_present = "gateway", conflicts_with = "gateway")]
        verifier_url: Option<String>,
        /// A gateway to go through, on this host, which cannot read anything.
        #[arg(long, requires = "gateway_key_file")]
        gateway: Option<String>,
        /// File holding the access key that gateway gave.
        #[arg(long, requires = "gateway")]
        gateway_key_file: Option<PathBuf>,
        /// The verifier's address, known out of band.
        #[arg(long)]
        verifier: String,
        #[arg(long)]
        key_file: PathBuf,
        #[arg(long, default_value = "http://127.0.0.1:9944/rpc")]
        rpc_url: String,
        #[arg(long, default_value = "http://127.0.0.1:8080")]
        rest_url: String,
        #[command(flatten)]
        network: NetworkArgs,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    bind: SocketAddr,
    /// Where to serve the same requests over TLS, for consumers behind a
    /// gateway that only relays. Absent: not offered.
    #[serde(default)]
    private_bind: Option<SocketAddr>,
    rpc_url: String,
    rest_url: String,
    /// This verifier's key. Not a provider's: a report is worth its signer.
    key_file: PathBuf,
    /// Accounts it answers, as a provider's `consumers_file`.
    callers_file: PathBuf,
    /// For the runner's job directories. The question is never written there.
    work_dir: PathBuf,
    environments: Vec<EnvironmentEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EnvironmentEntry {
    environment_file: PathBuf,
    engine_dir: PathBuf,
    model: PathBuf,
    /// Starts the engine. `{engine}`, `{model}`, `{port}` and `{key}` are
    /// replaced, and the environment's own arguments follow.
    engine_command: Vec<String>,
    /// Answers 200 once the engine is ready.
    ready_path: String,
    /// An `mbongo-runner:v1` runner. `{port}`, `{key}` and `{environment}` are
    /// replaced.
    runner_command: Vec<String>,
    /// The runner's own files, without its interpreter: what the environment
    /// names by their hash.
    runner_files: Vec<PathBuf>,
    /// Variables that the engine and the runner may inherit, such as Windows'
    /// `SystemRoot`.
    #[serde(default)]
    pass_env: Vec<String>,
    family: String,
    revision: String,
    accelerator_class: String,
}

/// The engine this verifier starts for itself, kept loaded.
struct OwnEngine {
    command: Vec<String>,
    /// All it inherits: another variable could change how it computes.
    variables: Vec<(String, String)>,
    port: u16,
    ready_path: String,
    child: Mutex<Option<Child>>,
}

impl OwnEngine {
    fn answers(&self) -> bool {
        let ask = || {
            use std::io::Write;
            let address = SocketAddr::from(([127, 0, 0, 1], self.port));
            let mut s = TcpStream::connect_timeout(&address, Duration::from_secs(1)).ok()?;
            s.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
            let path = &self.ready_path;
            write!(s, "GET {path} HTTP/1.0\r\nHost: 127.0.0.1\r\n\r\n").ok()?;
            let mut head = [0u8; 12];
            s.read_exact(&mut head).ok()?;
            Some(head.ends_with(b" 200"))
        };
        ask().unwrap_or(false)
    }

    /// Starts it if it is not running, and waits until it answers.
    fn ready(&self) -> Result<(), String> {
        let mut child = self.child.lock().map_err(|_| "engine lock")?;
        let running = child.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None)));
        if !running {
            let (program, args) = self.command.split_first().ok_or("empty engine command")?;
            let started = Command::new(program)
                .args(args)
                .env_clear()
                .envs(self.variables.iter().map(|(k, v)| (k, v)))
                .stdin(Stdio::null())
                // Not kept: an engine can write what it is asked.
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .map_err(|e| format!("engine: {}", e.kind()))?;
            *child = Some(started);
        }
        let deadline = Instant::now() + Duration::from_secs(300);
        while Instant::now() < deadline {
            if self.answers() {
                return Ok(());
            }
            let ended = child.as_mut().is_none_or(|c| !matches!(c.try_wait(), Ok(None)));
            if ended {
                return Err("the engine ended before it was ready".to_owned());
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        Err("the engine is not ready".to_owned())
    }
}

impl Drop for OwnEngine {
    fn drop(&mut self) {
        if let Ok(mut child) = self.child.lock() {
            if let Some(mut c) = child.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }
}

/// The existing subprocess runtime, over this verifier's own engine.
struct OwnRuntime {
    engine: Arc<OwnEngine>,
    runner: SubprocessRuntime,
}

impl RuntimeAdapter for OwnRuntime {
    fn identity(&self) -> RuntimeIdentity {
        self.runner.identity()
    }
    fn run(&self, job: &ResolvedJob, input: &[u8]) -> Result<RunOutput, RuntimeFailed> {
        if let Err(e) = self.engine.ready() {
            log::error!("verifier: {e}");
            return Err(RuntimeFailed);
        }
        self.runner.run(job, input)
    }
}

fn fill(command: &[String], values: &[(&str, String)]) -> Vec<String> {
    command
        .iter()
        .map(|word| {
            values.iter().fold(word.clone(), |w, (name, value)| {
                w.replace(&format!("{{{name}}}"), value)
            })
        })
        .collect()
}

fn name_and_value(s: &str) -> Result<(String, String), String> {
    let (name, value) = s.split_once('=').ok_or("not <name>=<value>")?;
    Ok((name.to_owned(), value.to_owned()))
}

fn text(path: &Path) -> String {
    path.display().to_string()
}

fn local(
    entry: EnvironmentEntry,
    work_dir: &Path,
    index: usize,
) -> Result<(Local, Arc<OwnEngine>), String> {
    let json = std::fs::read_to_string(&entry.environment_file)
        .map_err(|e| format!("environment: {}", e.kind()))?;
    let environment = ReplayEnvironment::parse(&json).map_err(|e| e.to_string())?;
    suitable(&environment).map_err(|e| format!("environment: {e}"))?;
    // What it will run, and not what it was told it runs.
    environment
        .check_files(&entry.engine_dir, &entry.model)
        .and_then(|()| environment.check_runner(&entry.runner_files))
        .map_err(|e| e.to_string())?;

    let port = TcpListener::bind(("127.0.0.1", 0))
        .and_then(|l| l.local_addr())
        .map_err(|e| format!("port: {}", e.kind()))?
        .port();
    let key = work_dir.join(format!("engine-{index}.key"));
    std::fs::write(&key, hex::encode(random_bytes::<32>()))
        .map_err(|e| format!("work directory: {}", e.kind()))?;
    let values = [
        ("engine", text(&entry.engine_dir)),
        ("model", text(&entry.model)),
        ("port", port.to_string()),
        ("key", text(&key)),
        ("environment", text(&entry.environment_file)),
    ];
    let mut command = fill(&entry.engine_command, &values);
    command.extend(environment.arguments.iter().cloned());
    let engine = Arc::new(OwnEngine {
        command,
        variables: entry
            .pass_env
            .iter()
            .filter_map(|name| Some((name.clone(), std::env::var(name).ok()?)))
            .chain(environment.variables.clone())
            .collect(),
        port,
        ready_path: entry.ready_path,
        child: Mutex::new(None),
    });
    let shelf = Arc::new(JobShelf::default());
    let runner = SubprocessRuntime::new(
        RunnerConfig {
            identity: RuntimeIdentity {
                family: entry.family,
                revision: entry.revision,
                binary_sha256: None,
                accelerator_class: entry.accelerator_class,
            },
            command: fill(&entry.runner_command, &values),
            pass_env: entry.pass_env,
            work_dir: work_dir.to_path_buf(),
            model_socket: None,
        },
        Arc::clone(&shelf) as Arc<dyn JobSource>,
    );
    let adapter = Arc::new(OwnRuntime {
        engine: Arc::clone(&engine),
        runner,
    });
    Ok((
        Local {
            environment,
            adapter,
            shelf,
        },
        engine,
    ))
}

/// Ctrl-C, or `SIGTERM` where there is one.
async fn stop_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {}
                _ = terminate.recv() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

async fn serve(config: Config, chain_id: ChainId) -> Result<(), String> {
    if !config.bind.ip().is_loopback() {
        return Err("refusing to bind: this service binds loopback only".to_owned());
    }
    let key = load_key_file(&config.key_file)?;
    let callers = Consumers::File(config.callers_file.clone());
    let accepted = callers.all().map_err(|e| e.to_string())?.len();
    std::fs::create_dir_all(&config.work_dir).map_err(|e| format!("work: {}", e.kind()))?;
    let mut locals = Vec::new();
    let mut engines = Vec::new();
    for (i, entry) in config.environments.into_iter().enumerate() {
        let (local, engine) = local(entry, &config.work_dir, i)?;
        println!("ENVIRONMENT={}", local.environment.digest());
        engine.ready()?;
        locals.push(local);
        engines.push(engine);
    }
    let verifier = Verifier::new(key.clone(), chain_id, locals);
    println!("VERIFIER=0x{}", hex::encode(verifier.address().0));
    println!("CALLERS={accepted}");
    let chain = RpcChainClient::new(config.rpc_url, config.rest_url);
    let listener = tokio::net::TcpListener::bind(config.bind)
        .await
        .map_err(|e| format!("bind: {}", e.kind()))?;
    println!(
        "VERIFIER_BIND={}",
        listener.local_addr().map_err(|e| e.to_string())?
    );
    let service = VerifierService::new(verifier, chain, callers);
    let (public, private) = private_transport::open(
        config.private_bind,
        key,
        Role::Verifier,
        chain_id,
        service.router(),
    )?;
    if let Some(address) = config.private_bind {
        println!("PRIVATE_BIND={address}");
    }
    tokio::spawn(private);
    axum::serve(listener, service.router().merge(public))
        .with_graceful_shutdown(async move {
            stop_signal().await;
            for engine in engines {
                drop(engine.child.lock().map(|mut c| c.take().map(|mut c| c.kill())));
            }
        })
        .await
        .map_err(|e| format!("serve: {}", e.kind()))
}

async fn run(cli: Cli) -> Result<(), String> {
    match cli.command {
        Action::Identity { key_file } => {
            println!("0x{}", hex::encode(load_key_file(&key_file)?.address().0));
            Ok(())
        }
        Action::Environment {
            engine_dir,
            model,
            family,
            revision,
            format,
            instruction_profile,
            runner_files,
            with_schema,
            probabilities,
            arguments,
        } => {
            let inside = || Component {
                source: "model-file".to_owned(),
                sha256: None,
            };
            let hash = if model.is_dir() {
                files_digest
            } else {
                file_sha256
            };
            let environment = ReplayEnvironment {
                schema: ENVIRONMENT_SCHEMA.to_owned(),
                engine: Engine {
                    family,
                    revision,
                    files_sha256: files_digest(&engine_dir).map_err(|e| e.to_string())?,
                    instruction_profile,
                },
                model: Model {
                    format,
                    sha256: hash(&model).map_err(|e| e.to_string())?,
                },
                tokenizer: inside(),
                chat_template: inside(),
                arguments,
                variables: std::collections::BTreeMap::new(),
                probabilities,
                runner: Runner {
                    contract: "mbongo-runner:v1".to_owned(),
                    files_sha256: named_files_digest(&runner_files).map_err(|e| e.to_string())?,
                },
                request: Request {
                    with_schema: with_schema.into_iter().collect(),
                },
            };
            println!("{}", String::from_utf8_lossy(&environment.canonical()));
            Ok(())
        }
        Action::Serve { config, network } => {
            let chain_id = network.chain_id()?;
            let bytes = std::fs::read(config).map_err(|e| format!("config: {}", e.kind()))?;
            let config = serde_json::from_slice(&bytes).map_err(|e| format!("config: {e}"))?;
            serve(config, chain_id).await
        }
        Action::Request {
            verifier_url,
            gateway,
            gateway_key_file,
            verifier,
            key_file,
            rpc_url,
            rest_url,
            network,
        } => {
            let chain_id = network.chain_id()?;
            let key = load_key_file(&key_file)?;
            let verifier =
                parse_hex32(&verifier).map(Address).ok_or("--verifier: not an address")?;
            let mut evidence = String::new();
            std::io::stdin()
                .take(MAX_EVIDENCE_BYTES)
                .read_to_string(&mut evidence)
                .map_err(|e| format!("evidence: {}", e.kind()))?;
            let evidence: Evidence =
                serde_json::from_str(&evidence).map_err(|_| "EVIDENCE_REFUSED: FORMAT")?;
            let chain = RpcChainClient::new(rpc_url, rest_url);
            let answer = if let (Some(url), Some(file)) = (gateway, gateway_key_file) {
                let way = Gateway::new(&url, &file)
                    .map_err(|e| e.to_string())?
                    .reach(Role::Verifier, verifier, chain_id, REPORT_TIMEOUT)
                    .await
                    .map_err(|e| e.to_string())?;
                request_report_at(&way, &key, &chain, chain_id, &evidence).await
            } else {
                let url = verifier_url.ok_or("no verifier")?;
                request_report(&url, verifier, &key, &chain, chain_id, &evidence).await
            };
            let (signed, report) = answer.map_err(|e| e.to_string())?;
            println!(
                "{}",
                serde_json::json!({ "report": report, "signed": signed })
            );
            Ok(())
        }
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    match run(Cli::parse()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(3)
        }
    }
}
