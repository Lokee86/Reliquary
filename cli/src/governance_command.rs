//! Operator commands and authenticated local inspection for governed RELs.

use super::*;
use reliquary_memory::{
    CompanionOAuthLoopback, ConfiguredRuntime, GovernanceProfileId, GovernanceScopeId,
    GovernedClient, GovernedClientSession, GovernedDaemon, GovernedRelOperation, GovernedRelTarget,
    GovernedService, HostHandoffKey, OwnerId,
};
use std::{collections::BTreeMap, path::PathBuf};
use zeroize::Zeroizing;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct ServiceConfig {
    profile_id: GovernanceProfileId,
    directory: PathBuf,
    policy: PathBuf,
    handoff_key_file: Option<PathBuf>,
    google_client_id: Option<String>,
    google_client_secret_file: Option<PathBuf>,
    runtime_config: Option<PathBuf>,
    #[serde(default)]
    phys: BTreeMap<OwnerId, PathBuf>,
}

impl ServiceConfig {
    fn load(path: &Path) -> Result<Self, ProductError> {
        let path = path.canonicalize()?;
        let mut config: Self = serde_json::from_slice(&fs::read(&path)?)
            .map_err(|_| invalid("invalid governance configuration"))?;
        let base = path
            .parent()
            .ok_or_else(|| invalid("configuration path is invalid"))?;
        config.directory = base.join(config.directory);
        config.policy = base.join(config.policy);
        for path in [
            &mut config.handoff_key_file,
            &mut config.google_client_secret_file,
            &mut config.runtime_config,
        ]
        .into_iter()
        .flatten()
        {
            *path = base.join(&*path);
        }
        for phy in config.phys.values_mut() {
            *phy = base.join(&*phy);
        }
        Ok(config)
    }

    fn service(&self) -> Result<GovernedService, ProductError> {
        let key = if let Some(path) = &self.handoff_key_file {
            let material = Zeroizing::new(fs::read_to_string(path)?);
            HostHandoffKey::from_bytes(parse_hex(material.trim(), "host handoff key")?)
        } else {
            HostHandoffKey::generate()?
        };
        GovernedService::open(&self.policy, &self.directory, self.profile_id, key)
    }

    fn google_client_secret(&self) -> Result<Option<Zeroizing<String>>, ProductError> {
        Ok(self
            .google_client_secret_file
            .as_ref()
            .map(fs::read_to_string)
            .transpose()?
            .map(|mut secret| {
                secret.truncate(secret.trim_end().len());
                Zeroizing::new(secret)
            }))
    }

    fn serve(self) -> Result<(), ProductError> {
        let mut service = self.service()?;
        if let Some(path) = &self.runtime_config {
            service = service.with_runtime(ConfiguredRuntime::from_path(path).map_err(|_| {
                ProductError::new(
                    ProductErrorKind::Unavailable,
                    "governed runtime configuration could not be opened",
                )
            })?);
        }
        for (owner, path) in &self.phys {
            service.mount_phylactery(*owner, path)?;
        }
        let mut daemon = GovernedDaemon::new(service);
        let client_secret = self.google_client_secret()?.map(|secret| (*secret).clone());
        if let Some(client_id) = self.google_client_id {
            daemon = daemon.with_google_oauth(client_id, client_secret)?;
        }
        daemon.serve()
    }
}

pub(super) fn run(args: &[String]) -> Result<Value, ProductError> {
    let [config, command, rest @ ..] = args else {
        return Err(invalid("expected governance <CONFIG> <COMMAND>"));
    };
    let config = ServiceConfig::load(Path::new(config))?;
    match (command.as_str(), rest) {
        ("serve", []) => {
            config.serve()?;
            Ok(json!({"ok":true}))
        }
        ("initialize-standalone", [scope, rel, phy]) => {
            let target = GovernedRelTarget {
                scope: scope
                    .parse()
                    .map_err(|_| invalid("invalid governance scope ID"))?,
                owner: rel.parse()?,
            };
            let phy: OwnerId = phy.parse()?;
            let path = config
                .phys
                .get(&phy)
                .ok_or_else(|| invalid("configure the registered PHY path"))?;
            if Phylactery::open(path)?.owner_id() != phy {
                return Err(invalid("configured PHY path names a different owner"));
            }
            let client_id = config
                .google_client_id
                .clone()
                .ok_or_else(|| invalid("standalone setup requires google_client_id"))?;
            GovernedService::initialize_standalone(
                &config.policy,
                config.profile_id,
                target,
                phy,
                client_id,
                config
                    .google_client_secret()?
                    .map(|secret| (*secret).clone()),
                open_login,
            )?;
            Ok(json!({"ok":true,"profile_id":config.profile_id}))
        }
        ("provision-keys", []) => {
            let service = config.service()?;
            let secret = recovery_secret("Existing recovery secret, or blank to generate one: ")?;
            if secret.is_empty() {
                GovernedService::generate_recovery_secret(|new| {
                    let prompt = Zeroizing::new(format!(
                        "Save this owner recovery secret in your credential store.\n{new}\nRe-enter the saved recovery secret: "
                    ));
                    let confirmed = recovery_secret(&prompt)?;
                    if confirmed.as_str() != new {
                        return Err(invalid("recovery secret confirmation did not match"));
                    }
                    service.provision_keys(&confirmed)
                })??;
            } else {
                service.provision_keys(&secret)?;
            }
            Ok(json!({"ok":true}))
        }
        ("recover-keys", []) => {
            let service = config.service()?;
            service.recover_keys(&recovery_secret("Owner recovery secret: ")?)?;
            Ok(json!({"ok":true}))
        }
        ("rotate-keys", []) => {
            let pending = config
                .service()?
                .rotate_keys(&recovery_secret("Owner recovery secret: ")?)?;
            Ok(json!({"ok":true,"retirement_pending":pending}))
        }
        ("backup", [destination]) => {
            config.service()?.backup_profile(destination)?;
            Ok(json!({"ok":true}))
        }
        ("restore", [backup]) => {
            if config.policy != config.directory.join("policy.sqlite3") {
                return Err(invalid(
                    "restore configuration requires policy.sqlite3 inside the new profile directory",
                ));
            }
            GovernedService::restore_profile(
                backup,
                &config.directory,
                config.profile_id,
                &recovery_secret("Owner recovery secret: ")?,
            )?;
            Ok(json!({"ok":true,"recovery_review_required":true}))
        }
        ("review-restored", []) => {
            let policy = config.service()?.restored_profile_policy()?;
            serde_json::to_value(policy).map_err(|_| invalid("invalid restored policy snapshot"))
        }
        ("approve-restored", [revision]) => {
            let revision = revision
                .parse()
                .map_err(|_| invalid("invalid expected policy revision"))?;
            config.service()?.review_restored_profile(revision)?;
            Ok(json!({"ok":true}))
        }
        ("convert", [source]) => {
            let owner = config.service()?.convert_rel_in_custody(source)?;
            Ok(json!({"ok":true,"owner_id":owner}))
        }
        ("enroll", [source]) => {
            let passphrase = if rel_file::has_passphrase(Path::new(source)) {
                Some(rel_file::prompt()?)
            } else {
                None
            };
            let owner = config
                .service()?
                .enroll_rel_in_custody(source, passphrase.as_deref().map(String::as_str))?;
            Ok(json!({"ok":true,"owner_id":owner}))
        }
        ("create", [owner, flag]) if flag == "--plain" => {
            let owner = owner.parse::<OwnerId>()?;
            config.service()?.create_plain_rel(owner)?;
            Ok(json!({"ok":true,"owner_id":owner}))
        }
        ("create", [owner]) => {
            let owner = owner.parse::<OwnerId>()?;
            config.service()?.create_protected_rel(owner)?;
            Ok(json!({"ok":true,"owner_id":owner}))
        }
        ("info", [file, scope]) => inspect(&config, file, scope, GovernedRelOperation::Info),
        ("verify", [file, scope]) => inspect(&config, file, scope, GovernedRelOperation::Verify),
        ("repair-tail", [file, scope]) => {
            inspect(&config, file, scope, GovernedRelOperation::RepairTail)
        }
        ("operate", [file, scope, request]) => {
            let request =
                serde_json::from_str(request).map_err(|_| invalid("invalid governed operation"))?;
            inspect(&config, file, scope, request)
        }
        _ => Err(invalid("unsupported governance command or arguments")),
    }
}

fn inspect(
    config: &ServiceConfig,
    file: &str,
    scope: &str,
    operation: GovernedRelOperation,
) -> Result<Value, ProductError> {
    let (client, target) = validate_target(config, file, scope)?;
    let session = sign_in(&client, |url| {
        open_login(url);
        Ok(())
    })?;
    client.operate_rel(&session, target, operation)
}

pub(crate) fn target(
    config: &Path,
    file: &str,
    scope: &str,
) -> Result<(GovernedClient, GovernedRelTarget), ProductError> {
    validate_target(&ServiceConfig::load(config)?, file, scope)
}

fn validate_target(
    config: &ServiceConfig,
    file: &str,
    scope: &str,
) -> Result<(GovernedClient, GovernedRelTarget), ProductError> {
    let owner = match file.parse::<OwnerId>() {
        Ok(owner) => owner,
        Err(_) => {
            let header = Rel::protected_info(file)?
                .ok_or_else(|| invalid("use the registered owner ID for a plain governed REL"))?;
            if let Some(profile_id) = header.governing_profile_id.as_deref()
                && profile_id != config.profile_id.to_string()
            {
                return Err(invalid("REL and configured governing profile differ"));
            }
            header.owner_id
        }
    };
    let scope = scope
        .parse::<GovernanceScopeId>()
        .map_err(|_| invalid("invalid governance scope ID"))?;
    let client = GovernedClient::for_profile(&config.directory, config.profile_id)?;
    Ok((client, GovernedRelTarget { scope, owner }))
}

pub(crate) fn sign_in(
    client: &GovernedClient,
    open: impl FnOnce(&str) -> Result<(), ProductError>,
) -> Result<GovernedClientSession, ProductError> {
    let callback = CompanionOAuthLoopback::bind()
        .map_err(|error| ProductError::new(ProductErrorKind::Unavailable, error.to_string()))?;
    let start = client.begin_standalone(callback.redirect_uri())?;
    open(&start.authorization_url)?;
    let proof = callback
        .receive(&start)
        .map_err(|error| ProductError::new(ProductErrorKind::Unauthorized, error.to_string()))?;
    client.complete_standalone(start.request, proof)
}

fn open_login(url: &str) {
    eprintln!("Open this sign-in URL in your browser.");
    eprintln!("{url}");
}

fn recovery_secret(prompt: &str) -> Result<Zeroizing<String>, ProductError> {
    Ok(crate::rel_file::prompt_secret(prompt)?)
}
