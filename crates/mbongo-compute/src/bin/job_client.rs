//! A standalone generic job client: submits one job to one provider and
//! verifies the result against the chain, up to T1.
//!
//! ```text
//! job_client --provider-endpoint <file> --job-spec <file> --input <file>
//!            --key-file <file> [--rpc-url …] [--rest-url …] [--timeout-secs n]
//!            <--dev | --genesis <file>>
//! ```
//!
//! `--dev | --genesis <file>`, exactly one, names the network every
//! transaction is signed for (RFC 0006 §2). It is this binary's own
//! configuration: no endpoint chooses it.
//!
//! `--provider-endpoint` names a `provider-endpoint-v1` file: TLS 1.3, against
//! that provider's own trust anchors. `--provider <url> --executor <hex>` is
//! plain HTTP, for a provider on this host only.
//!
//! `--gateway <url> --gateway-key-file <file> --executor <hex>` goes through a
//! gateway that only relays: TLS 1.3 to the provider's own process, whose
//! certificate this executor signed. Neither the job, nor the answer, nor the
//! task's number is shown to the gateway.
//!
//! `--declaration` submits nothing: it asks the provider for its signed
//! declaration, verifies it, and prints it with the decision of
//! `provider-policy-v1` for the `--model` values given.
//!
//! `--stdin` takes the job spec and the input from standard input, as
//! `{"job_spec": "<hex>", "input": "<hex>"}`, so that neither is in a file.
//!
//! Prints a JSON report and exits 0 on a verified result; exits 3 when the
//! job failed or could not be verified, with the code on stderr. The key is
//! read from a file, never the command line.

use std::io::Read;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use clap::Parser;
use mbongo_compute::chain::RpcChainClient;
use mbongo_compute::clock::{Clock, SystemClock};
use mbongo_compute::data_plane::LocalKey;
use mbongo_compute::mvp::client::{load_key_file, parse_hex32};
use mbongo_compute::network::NetworkArgs;
use mbongo_compute::private_transport::{Gateway, Role};
use mbongo_compute::provider::client::{run_job, ProviderClient, WaitPolicy};
use mbongo_compute::provider::endpoint::ProviderEndpoint;
use mbongo_core::{Address, ChainId};

/// Largest job read from standard input.
const MAX_STDIN_BYTES: u64 = 512 * 1024;
/// Longest single request through a gateway.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(600);

#[derive(Parser)]
#[command(name = "job_client", about = "Submit a generic job to one provider")]
struct Cli {
    /// The provider's endpoint file.
    #[arg(long, conflicts_with_all = ["provider", "executor", "gateway"], required_unless_present_any = ["provider", "gateway"])]
    provider_endpoint: Option<PathBuf>,
    /// The provider's base URL, on this host.
    #[arg(long, requires = "executor", conflicts_with = "gateway")]
    provider: Option<String>,
    /// A gateway to go through, on this host, which cannot read the job.
    #[arg(long, requires_all = ["executor", "gateway_key_file"])]
    gateway: Option<String>,
    /// File holding the access key that gateway gave.
    #[arg(long, requires = "gateway")]
    gateway_key_file: Option<PathBuf>,
    /// The provider's executor address, known out of band: the signature's
    /// recipient and the task's executor.
    #[arg(long)]
    executor: Option<String>,
    /// Print the provider's verified declaration, and submit nothing.
    #[arg(long, conflicts_with_all = ["job_spec", "input", "stdin"])]
    declaration: bool,
    /// Read the job spec and the input from standard input.
    #[arg(long, conflicts_with_all = ["job_spec", "input"])]
    stdin: bool,
    /// With `--declaration`: an acceptable model, `<id>@<SHA-256>`.
    #[arg(long, requires = "declaration")]
    model: Vec<String>,
    /// The canonical job spec.
    #[arg(long, required_unless_present_any = ["declaration", "stdin"])]
    job_spec: Option<PathBuf>,
    /// The input bytes.
    #[arg(long, required_unless_present_any = ["declaration", "stdin"])]
    input: Option<PathBuf>,
    /// File holding the client's key seed (64 hex characters).
    #[arg(long)]
    key_file: PathBuf,
    /// Node JSON-RPC endpoint.
    #[arg(long, default_value = "http://127.0.0.1:9944/rpc")]
    rpc_url: String,
    /// Node REST endpoint.
    #[arg(long, default_value = "http://127.0.0.1:8080")]
    rest_url: String,
    /// Give up after this long.
    #[arg(long, default_value_t = 180)]
    timeout_secs: u64,
    /// The network the ComputeTask is signed for.
    #[command(flatten)]
    network: NetworkArgs,
}

/// The job, without a file that would hold it.
fn from_stdin() -> Result<(Vec<u8>, Vec<u8>), String> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Job {
        job_spec: String,
        input: String,
    }
    let mut text = String::new();
    std::io::stdin()
        .take(MAX_STDIN_BYTES)
        .read_to_string(&mut text)
        .map_err(|e| format!("stdin: {}", e.kind()))?;
    // No detail: an error must not quote the input.
    let job: Job = serde_json::from_str(&text).map_err(|_| "stdin: not a job")?;
    let bytes = |s: &str| hex::decode(s).map_err(|_| "stdin: not hex");
    Ok((bytes(&job.job_spec)?, bytes(&job.input)?))
}

async fn run(cli: Cli) -> Result<String, String> {
    let chain_id = cli.network.chain_id()?;
    let key = load_key_file(&cli.key_file)?;
    let (executor, client) = if let Some(file) = &cli.provider_endpoint {
        let endpoint = ProviderEndpoint::load(file).map_err(|e| e.to_string())?;
        (
            endpoint.executor(),
            ProviderClient::secure(&endpoint, key.clone()),
        )
    } else {
        let executor = cli.executor.as_deref().and_then(parse_hex32);
        let executor = executor.ok_or("executor is not 32 bytes of hex")?;
        let executor = Address(executor);
        if let (Some(url), Some(file)) = (&cli.gateway, &cli.gateway_key_file) {
            let gateway = Gateway::new(url, file).map_err(|e| e.to_string())?;
            let way = gateway
                .reach(Role::Provider, executor, chain_id, REQUEST_TIMEOUT)
                .await
                .map_err(|e| e.to_string())?;
            return finish(
                cli,
                chain_id,
                &key,
                executor,
                &ProviderClient::through(way, key.clone()),
            )
            .await;
        }
        let provider = cli.provider.as_deref().ok_or("no provider")?;
        (
            executor,
            ProviderClient::new(provider, key.clone(), executor),
        )
    };
    let client = client.map_err(|e| e.to_string())?;
    finish(cli, chain_id, &key, executor, &client).await
}

async fn finish(
    cli: Cli,
    chain_id: ChainId,
    key: &LocalKey,
    executor: Address,
    client: &ProviderClient,
) -> Result<String, String> {
    let timeout = Duration::from_secs(cli.timeout_secs);
    if cli.declaration {
        let asked = tokio::time::timeout(timeout, client.declaration()).await;
        let (declaration, signed) =
            asked.map_err(|_| "timed out: the declaration")?.map_err(|e| e.to_string())?;
        let decision = declaration.assess(executor, &cli.model, SystemClock.now());
        let codes: Vec<String> = decision.codes().iter().map(ToString::to_string).collect();
        return Ok(serde_json::json!({
            "declaration": declaration,
            "signed": signed,
            "eligible": decision.eligible,
            "reasons": codes,
        })
        .to_string());
    }
    let read = |p: &Option<PathBuf>| {
        let path = p.as_ref().ok_or("no job")?;
        std::fs::read(path).map_err(|e| format!("read: {}", e.kind()))
    };
    let (job_spec, input) = if cli.stdin {
        from_stdin()?
    } else {
        (read(&cli.job_spec)?, read(&cli.input)?)
    };
    let chain = RpcChainClient::new(cli.rpc_url, cli.rest_url);
    let wait = WaitPolicy {
        timeout,
        poll: Duration::from_millis(300),
    };
    let report = run_job(client, &chain, key, &chain_id, &job_spec, &input, wait)
        .await
        .map_err(|e| e.to_string())?;
    serde_json::to_string(&report).map_err(|e| e.to_string())
}

#[tokio::main]
async fn main() -> ExitCode {
    match run(Cli::parse()).await {
        Ok(report) => {
            println!("{report}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(3)
        }
    }
}
