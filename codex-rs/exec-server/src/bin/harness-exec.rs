//! Private stdio entry point for the disposable harness executor image.
use codex_exec_server::ExecServerRuntimeOptions;
use codex_http_client::HttpClientFactory;
use codex_http_client::OutboundProxyPolicy;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    match std::env::args().nth(1).as_deref() {
        Some(codex_exec_server::CODEX_ARG0_EXEC_HELPER_ARG1) => {
            codex_exec_server::run_arg0_exec_helper_main()
        }
        Some(codex_exec_server::CODEX_FS_HELPER_ARG1) => codex_exec_server::run_fs_helper_main(),
        None => {}
        _ => return Err("only private stdio is supported".into()),
    }
    codex_build_info::initialize!();
    let options = ExecServerRuntimeOptions::new(std::env::current_exe()?, None)?;
    codex_exec_server::run_main(
        "stdio",
        options,
        HttpClientFactory::new(OutboundProxyPolicy::ReqwestDefault),
    )
    .await
}
