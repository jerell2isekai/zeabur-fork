//! Whether a plan is applied at once or asks first, and how to take it back.
//!
//! The server answers once for each plan, and every client follows the answer: the web interface
//! shows a dialog, an agent asks its person. A plan asks when a service stops, when data goes, when
//! somebody gains or loses access, or when the plan does more than was asked for. Everything else
//! is applied at once [nng-confirmation].
//!
//! The reasons come from what the plan writes ([`PlannedObject`]) and does ([`Preview`]), however
//! it was asked for, so a form, an edited YAML and an agent get the same answer for the same
//! result. An object of a kind this module does not know asks. A form that already says a reason,
//! such as "Make public", does not ask again; the plan still gives the reason.
//!
//! A name is typed only when a disk, a database, a bucket, an object storage or a project goes.
//!
//! [nng-confirmation]: https://www.nngroup.com/articles/confirmation-dialog/

#![expect(
    clippy::disallowed_types,
    reason = "a plan write carries the raw object of any kind"
)]

mod data;
mod undo;

use std::collections::BTreeSet;

pub(super) use data::facts;
use serde::{Deserialize, Serialize};
use serde_json::Value;
pub(super) use undo::undo;
use utoipa::ToSchema;
use zeabur_graph::{Snapshot, Workload, maintenance_of, workloads};
use zeabur_kube::k8s_openapi::api::core::v1::{Container, PodSpec, ServiceSpec, VolumeMount};
use zeabur_kube::k8s_openapi::api::networking::v1::NetworkPolicySpec;
use zeabur_kube::k8s_openapi::jiff::Timestamp;
use zeabur_model::adapters::selector::matches;
use zeabur_model::adapters::traefik::{MIDDLEWARES_ANNOTATION, basic_auth_name, error_pages_name};
use zeabur_model::http_route::{FilterType, HttpRoute};
use zeabur_model::kernel::builder::BINDING;
use zeabur_model::kernel::isolation::{PROJECT_POLICY, allow_name};
use zeabur_model::{GATEWAY_GROUP, WorkloadKind, WorkloadRef, pod_template_path};
use zeabur_modules::databases::DatabaseProvider;
use zeabur_modules::percona_mongodb::crd::PerconaServerMongoDBRestore;
use zeabur_modules::{k8up, modules, percona_mongodb, seaweedfs};
use zeabur_plan::json::{ReadError, meta_of, pointer, read, read_at};
use zeabur_plan::{Change, ObjectName, Plan, PlannedObject, RESTARTED_AT, Target, Warning, Write};

use super::preview::{DataLossKind, Preview, RolloutAction, hosts};

/// What to do with a plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum Answer {
    /// Apply it at once.
    Apply,
    /// Show the person its reasons and wait for a yes.
    Ask,
}

/// Why a plan asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum AskReason {
    /// It deletes an object or a project.
    Deletes,
    /// Data goes that is more than scratch space, or a backup is restored over it.
    LosesData,
    /// It removes ConfigMap or Secret keys.
    DeletesKeys,
    /// The workloads stop until they are scaled up.
    Stops,
    /// The workloads, or a database, are down for a moment.
    Interrupts,
    /// It changes what an operator runs, and only the operator knows what restarts.
    ChangesDatabase,
    /// It moves or removes a mount, so the service no longer finds its files there.
    Storage,
    /// A hostname stops working.
    RemovesDomain,
    /// A public port closes.
    ClosesPort,
    /// Fewer visitors reach the service: a password, allowed addresses, a redirect or maintenance.
    LimitsAccess,
    /// A NetworkPolicy or egress limit shuts pods off.
    Isolates,
    /// The project's own NetworkPolicy keeps other projects out.
    IsolatesProject,
    /// A hostname opens the service to everyone.
    MakesPublic,
    /// A port opens to the internet.
    OpensPort,
    /// A password, an address limit or a NetworkPolicy goes, so more can connect.
    OpensAccess,
    /// YAML that a person typed.
    YamlEdit,
    /// A newer revision of a template.
    UpgradesTemplate,
    /// Another tool or person holds a field it writes.
    OtherOwner,
    /// A warning of the plan, or of Kubernetes, that the person must read first.
    Warning,
}

/// One reason, with the workloads it names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AskCause {
    /// The reason.
    pub reason: AskReason,
    /// For `interrupts` and `stops`, the workloads; empty otherwise.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub workloads: Vec<WorkloadRef>,
}

/// What is known of the newest backup of some data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum LastBackup {
    /// It can be restored to this time.
    Restorable {
        /// When.
        #[schema(value_type = String, format = DateTime)]
        at: Timestamp,
    },
    /// A backup finished then, but no restore point of it is known.
    Finished {
        /// When.
        #[schema(value_type = String, format = DateTime)]
        at: Timestamp,
    },
    /// Everything that could show a backup was read, and there is none.
    None,
    /// Something did not read, so there may be one.
    Unread,
}

/// A disk or a database that a deletion takes or offers to take.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DataFacts {
    /// The object.
    pub object: ObjectName,
    /// How large the disk is, a Kubernetes quantity; absent for a database.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
    /// Its newest backup; absent for a disk of a database, which is backed up with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_backup: Option<LastBackup>,
}

/// What a deletion takes with it that the plan's objects do not say.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DeletionFacts {
    /// The services that connect to what goes, as the project shows its connections; absent when
    /// that did not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub affected: Option<Vec<WorkloadRef>>,
    /// The disks and databases.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub data: Vec<DataFacts>,
}

/// The answer to a plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Decision {
    /// Apply it at once, or ask.
    pub answer: Answer,
    /// Why it asks, each reason once; empty when it does not.
    pub reasons: Vec<AskCause>,
    /// The name the person types before it is applied; absent when no name is needed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub type_name: Option<String>,
    /// The changes that take it back, planned like any other; absent when it cannot be taken back.
    /// The deletion of an object that the plan creates gets its `uid` from the apply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo: Option<Vec<Change>>,
    /// For a deletion, what else a person needs to know.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deletion: Option<DeletionFacts>,
}

/// Each reason once, in the order found.
#[derive(Default)]
struct Causes(Vec<AskCause>);

impl Causes {
    fn has(&self, reason: AskReason) -> bool {
        self.0.iter().any(|c| c.reason == reason)
    }

    fn when(&mut self, is: bool, reason: AskReason) {
        if is {
            self.add(reason, None);
        }
    }

    fn add(&mut self, reason: AskReason, workload: Option<&WorkloadRef>) {
        let at = self
            .0
            .iter()
            .position(|c| c.reason == reason)
            .unwrap_or_else(|| {
                self.0.push(AskCause {
                    reason,
                    workloads: Vec::new(),
                });
                self.0.len() - 1
            });
        if let (Some(cause), Some(workload)) = (self.0.get_mut(at), workload)
            && !cause.workloads.contains(workload)
        {
            cause.workloads.push(workload.clone());
        }
    }
}

/// The answer to `plan`, made from `changes`, without its deletion facts.
///
/// # Errors
///
/// When an object does not read as its kind.
pub(super) fn decide(
    project: &str,
    changes: &[Change],
    plan: &Plan,
    preview: &Preview,
    snapshot: Option<&Snapshot>,
) -> Result<Decision, ReadError> {
    use AskReason as R;
    let mut causes = Causes::default();
    let all = &plan.objects;
    causes.when(all.iter().any(deletes), R::Deletes);
    // Nobody reaches a project that is not there yet.
    let new = |o: &PlannedObject| o.target.kind == "Namespace" && o.before.is_none();
    let new_project = all.iter().any(new);
    let raw = |c: &Change| matches!(c, Change::Create { .. } | Change::Edit { .. });
    let written = changes.iter().any(raw);
    for change in changes {
        of_change(change, &mut causes);
    }
    for object in all {
        of_object(object, &mut causes);
        // Zeabur writes one binding itself, for its builder.
        let role = object.target.resource().group == "rbac.authorization.k8s.io";
        let builder = object.target.name == BINDING && !written;
        causes.when(role && object.after.is_some() && !builder, R::Warning);
        causes.when(loses_mount(object)?, R::Storage);
        causes.when(overwrites(object, all)?, R::LosesData);
        if object.target.kind == "NetworkPolicy" && !new_project {
            of_policy(object, snapshot, &mut causes);
        }
    }
    of_reach(plan, preview, &mut causes)?;
    of_preview(preview, &mut causes);
    for warning in &plan.warnings {
        of_warning(warning, &mut causes);
    }
    // Lost data does not come back with the objects.
    let undo = (!causes.has(R::LosesData)).then(|| undo(changes, all));
    let reasons = causes.0;
    Ok(Decision {
        answer: if reasons.is_empty() {
            Answer::Apply
        } else {
            Answer::Ask
        },
        reasons,
        type_name: type_name(project, plan, preview),
        undo: undo.flatten(),
        deletion: None,
    })
}

/// The reasons that only the change says: its objects are those of another change that does not
/// ask.
fn of_change(change: &Change, causes: &mut Causes) {
    // A setting that is turned off deletes the same route, policy or middleware.
    if let Change::Delete { resource, name, .. } = change {
        let own = resource.resource == "networkpolicies" && own_policy(name);
        causes.when(!own, AskReason::Deletes);
    }
    // A form writes the same fields.
    if let Change::Edit {
        spec_only,
        generated,
        ..
    } = change
    {
        causes.when(!spec_only && !generated, AskReason::YamlEdit);
    }
    // A new service of the template writes the same objects.
    let upgrade = matches!(change, Change::UpgradeTemplate(_));
    causes.when(upgrade, AskReason::UpgradesTemplate);
}

/// Whether `object` goes. A setting that is turned off deletes objects of some kinds: what that
/// does has a reason of its own.
fn deletes(object: &PlannedObject) -> bool {
    matches!(object.write, Write::Delete { .. })
        && !matches!(
            object.target.kind.as_str(),
            "Ingress"
                | "HTTPRoute"
                | "Middleware"
                | "NetworkPolicy"
                | "Service"
                | "ConfigMap"
                | "Secret"
        )
}

/// The reasons that an object shows by itself.
fn of_object(object: &PlannedObject, causes: &mut Causes) {
    use AskReason as R;
    let (before, after) = (object.before.as_ref(), object.after.as_ref());
    let changed = |path: &str| object.changes.iter().any(|c| c.path.starts_with(path));
    let edited = before.is_some() && after.is_some();
    causes.when(
        !known(&object.target) && after.is_some() && (before.is_none() || changed("")),
        R::Warning,
    );
    // An operator restarts its pods for this annotation.
    causes.when(
        edited
            && WorkloadKind::parse(&object.target.kind).is_none()
            && object.changes.iter().any(|c| c.path.contains(RESTARTED_AT)),
        R::Interrupts,
    );
    let limits = match object.target.kind.as_str() {
        "Middleware" => object
            .changes
            .iter()
            .any(|c| c.path.starts_with("spec") && !c.path.starts_with("spec.errors")),
        "Secret" => changed("data.users") && object.target.name.ends_with(&basic_auth_name("")),
        _ => false,
    };
    causes.when(edited && limits, R::LimitsAccess);
    // `deletes` stands for the keys that go with a deleted object, not for those of another one.
    causes.when(
        removes_keys(object) && (after.is_some() || !causes.has(R::Deletes)),
        R::DeletesKeys,
    );
    causes.when(
        operated(&object.target) && edited && changed("spec"),
        R::ChangesDatabase,
    );
    causes.when(
        !object.owners.is_empty() || !object.conflicts.is_empty(),
        R::OtherOwner,
    );
    causes.when(!object.warnings.is_empty(), R::Warning);
}

/// Whether Zeabur knows what an object of this kind does: Kubernetes has it, or a module reads
/// it. A K8up restore has a reason of its own ([`overwrites`]), and a `PodConfig` is part of a
/// disk's backups.
fn known(target: &Target) -> bool {
    let group = target.resource().group;
    match group.as_str() {
        GATEWAY_GROUP => target.kind == "HTTPRoute",
        "traefik.io" => target.kind == "Middleware",
        group => {
            !group.contains('.')
                || group.ends_with(".k8s.io")
                || is(target, &k8up::RESTORES)
                || is(target, &k8up::POD_CONFIGS)
                || modules()
                    .iter()
                    .flat_map(|m| m.reads)
                    .any(|read| read.group == group && read.kind == target.kind)
        }
    }
}

/// Whether a path of `object` that had files of a volume has them no more.
fn loses_mount(object: &PlannedObject) -> Result<bool, ReadError> {
    let (Some(before), Some(after)) = (&object.before, &object.after) else {
        return Ok(false);
    };
    let kept = mounts(&object.target, after)?;
    Ok(!mounts(&object.target, before)?.is_subset(&kept))
}

/// The spec of the pods that `object` makes, or of `object` itself, a Pod.
fn pods(target: &Target, object: &Value) -> Result<Option<PodSpec>, ReadError> {
    let path = match target.kind.as_str() {
        "Pod" => Some(&[][..]),
        kind => pod_template_path(&target.api_version, kind),
    };
    path.map_or(Ok(None), |path| {
        read_at(object, &format!("{}/spec", pointer(path)))
    })
}

/// Each path, with its container and what it shows, where `object` has files that outlive its pod.
fn mounts(target: &Target, object: &Value) -> Result<BTreeSet<String>, ReadError> {
    let spec = pods(target, object)?.unwrap_or_default();
    let volumes = spec.volumes.unwrap_or_default();
    let shown = |(container, mount): (&Container, &VolumeMount)| {
        let volume = volumes.iter().find(|v| v.name == mount.name);
        let made = volume.is_some_and(|v| {
            v.config_map.is_some()
                || v.secret.is_some()
                || v.projected.is_some()
                || v.downward_api.is_some()
                || v.empty_dir.is_some()
        });
        let claim = volume.map(|v| &v.persistent_volume_claim);
        (!made).then(|| format!("{} {mount:?} {claim:?}", container.name))
    };
    let all = spec
        .containers
        .iter()
        .chain(spec.init_containers.iter().flatten());
    let mounts = all.flat_map(|c| c.volume_mounts.iter().flatten().map(move |m| (c, m)));
    Ok(mounts.filter_map(shown).collect())
}

/// Whether `name` is a policy of the project's settings: who reaches it from other projects.
fn own_policy(name: &str) -> bool {
    name == PROJECT_POLICY || name.starts_with(&allow_name(""))
}

/// Who reaches whom after a NetworkPolicy changes. Kubernetes adds up the rules of all policies
/// that select a pod [k8s-network-policies], so what one policy changes depends on the others. It
/// therefore asks for every rule that selects, before or after, a pod that is there.
///
/// [k8s-network-policies]: https://kubernetes.io/docs/concepts/services-networking/network-policies/
fn of_policy(object: &PlannedObject, snapshot: Option<&Snapshot>, causes: &mut Causes) {
    use AskReason as R;
    let project = object.target.name == PROJECT_POLICY;
    let own = own_policy(&object.target.name);
    let raw = |object| read_at::<Value>(object, "/spec").ok().flatten();
    match (&object.before, &object.after) {
        (Some(_), None) if project => causes.add(R::OpensAccess, None),
        (Some(_), None) if own => causes.add(R::LimitsAccess, None),
        (None, Some(_)) if project => causes.add(R::IsolatesProject, None),
        (None, Some(_)) if own => causes.add(R::OpensAccess, None),
        (was, Some(now)) if was.as_ref().and_then(raw) != raw(now) => {
            let spec = |object| Ok(read_at(object, "/spec")?.unwrap_or_default());
            let specs: Result<Vec<_>, ReadError> = was.iter().chain([now]).map(spec).collect();
            let (Some(snapshot), Ok(specs)) = (snapshot, specs) else {
                return causes.add(R::Isolates, None);
            };
            if selects(&specs, snapshot) {
                let opens = specs.last().is_some_and(lets_everyone_in);
                causes.when(opens, R::OpensAccess);
                causes.when(!opens, R::Isolates);
            }
        }
        // `deletes` or the warning that names what the policy held back stands for a deletion.
        _ => {}
    }
}

/// Whether one of `policies` selects a pod of the project, or one that a workload makes.
fn selects(policies: &[NetworkPolicySpec], snapshot: &Snapshot) -> bool {
    let templates = workloads(snapshot)
        .into_iter()
        .filter_map(Workload::pod_template)
        .filter_map(|template| template.metadata.as_ref());
    let pods = snapshot.pods.iter().map(|pod| &pod.metadata);
    templates.chain(pods).any(|meta| {
        let labels = meta.labels.clone().unwrap_or_default();
        policies
            .iter()
            .any(|p| matches(&p.pod_selector.clone().unwrap_or_default(), &labels))
    })
}

/// Whether `policy` lets everyone in on every port and limits nothing that its pods send.
fn lets_everyone_in(policy: &NetworkPolicySpec) -> bool {
    let mut types = policy.policy_types.iter().flatten();
    let mut rules = policy.ingress.iter().flatten();
    let egress = policy.egress.is_some() || types.any(|t| t == "Egress");
    !egress
        && rules.any(|rule| rule.from.as_ref().is_none_or(Vec::is_empty) && rule.ports.is_none())
}

/// Whether `object` restores a backup over a disk or a database that the plan does not make.
fn overwrites(object: &PlannedObject, all: &[PlannedObject]) -> Result<bool, ReadError> {
    let Some(after) = &object.after else {
        return Ok(false);
    };
    let over = if is(&object.target, &k8up::RESTORES) {
        let restore: k8up::crd::Restore = read(after)?;
        let folder = restore.spec.restore_method.and_then(|m| m.folder);
        folder.map(|f| ("PersistentVolumeClaim", f.claim_name))
    } else if is(&object.target, &percona_mongodb::RESTORES) {
        let restore: PerconaServerMongoDBRestore = read(after)?;
        let cluster = restore.spec.cluster_name;
        cluster.map(|name| ("PerconaServerMongoDB", name))
    } else {
        None
    };
    Ok(over.is_some_and(|(kind, name)| {
        !all.iter()
            .any(|o| o.before.is_none() && o.target.kind == kind && o.target.name == name)
    }))
}

/// What the internet reaches through some objects. A port or a limit of one object, or of one
/// rule of a route, does not stand for that of another.
#[derive(Default)]
struct Reach<'a> {
    /// The hostnames; `*` for a route that names none. A new path of a public one is no reason.
    hosts: BTreeSet<String>,
    /// What keeps visitors of a hostname out, and whether it does so for everyone: a redirect or
    /// maintenance does, and its end opens nothing.
    limits: BTreeSet<(String, bool, String, &'a Target)>,
    /// The open ports, with their protocol; 0 for all ports of pods on the server's network.
    ports: BTreeSet<(&'a Target, i32, Option<String>)>,
}

impl<'a> Reach<'a> {
    fn read(&mut self, target: &'a Target, object: &Value) -> Result<(), ReadError> {
        if let Some(spec) = pods(target, object)? {
            let host = spec.host_network == Some(true);
            self.ports.extend(host.then_some((target, 0, None)));
            let ports = spec
                .containers
                .into_iter()
                .chain(spec.init_containers.into_iter().flatten())
                .flat_map(|c| c.ports.unwrap_or_default());
            self.ports
                .extend(ports.filter_map(|p| Some((target, p.host_port?, p.protocol))));
            return Ok(());
        }
        let mut names = hosts(&target.kind, object)?;
        let mut limits = Vec::new();
        match target.kind.as_str() {
            "Service" => {
                let spec: ServiceSpec = read_at(object, "/spec")?.unwrap_or_default();
                let node = spec.type_.as_deref() == Some("NodePort");
                let balancer = spec.type_.as_deref() == Some("LoadBalancer");
                if node || balancer || spec.external_ips.is_some() {
                    let ports = spec.ports.into_iter().flatten();
                    self.ports.extend(ports.map(|port| {
                        let on_node = port.node_port.filter(|_| node);
                        (target, on_node.unwrap_or(port.port), port.protocol)
                    }));
                }
                return Ok(());
            }
            "Ingress" => {
                if let Some((_, hosts)) = maintenance_of(&read(object)?) {
                    let limits = hosts.into_iter().map(|h| (h, true, String::new(), target));
                    self.limits.extend(limits);
                    return Ok(());
                }
                let meta = meta_of(object)?;
                let own = format!("{}-{}", meta.namespace.unwrap_or_default(), target.name);
                let list = meta.annotations.unwrap_or_default();
                let list = list.get(MIDDLEWARES_ANNOTATION).into_iter();
                for name in list.flat_map(|l| l.split(',')).map(str::trim) {
                    let what = name.strip_prefix(&own).unwrap_or(name);
                    if !what.is_empty() && !what.starts_with(&error_pages_name("")) {
                        limits.push((what.starts_with("-redirect-"), what.to_owned()));
                    }
                }
            }
            "HTTPRoute" => {
                let rules = read::<HttpRoute>(object)?.spec.rules.into_iter().flatten();
                for (at, rule) in rules.enumerate() {
                    for filter in rule.filters.into_iter().flatten() {
                        // What the route leaves to its controller can be a password.
                        if matches!(
                            filter.r#type,
                            FilterType::ExtensionRef | FilterType::Unknown
                        ) {
                            let path = format!("/spec/rules/{at}/filters");
                            let filters: Value = read_at(object, &path)?.unwrap_or_default();
                            limits.push((false, format!("{at} {filters}")));
                        }
                        let to = filter.request_redirect.and_then(|r| r.hostname);
                        limits.extend(to.map(|to| (true, format!("{at} {to}"))));
                    }
                    let mut backends = rule.backend_refs.iter().flatten();
                    if backends.any(|b| b.weight == Some(0)) {
                        limits.push((true, at.to_string()));
                    }
                }
            }
            _ => return Ok(()),
        }
        if names.is_empty() {
            names.push("*".to_owned());
        }
        for host in names {
            let of_host = |(all, what): &(_, String)| (host.clone(), *all, what.clone(), target);
            self.limits.extend(limits.iter().map(of_host));
            self.hosts.insert(host);
        }
        Ok(())
    }
}

/// What the plan's objects, as a whole, open and close to the internet: a hostname that moves to
/// another route neither opens nor stops.
fn of_reach(plan: &Plan, preview: &Preview, causes: &mut Causes) -> Result<(), ReadError> {
    use AskReason as R;
    let (mut was, mut will) = (Reach::default(), Reach::default());
    for object in &plan.objects {
        if let Some(before) = &object.before {
            was.read(&object.target, before)?;
        }
        if let Some(after) = &object.after {
            will.read(&object.target, after)?;
        }
    }
    let opens = |host: &String| {
        preview.domains.contains(host) || (host == "*" && !was.hosts.contains(host))
    };
    causes.when(!was.hosts.is_subset(&will.hosts), R::RemovesDomain);
    causes.when(will.hosts.iter().any(opens), R::MakesPublic);
    causes.when(!was.ports.is_subset(&will.ports), R::ClosesPort);
    causes.when(!will.ports.is_subset(&was.ports), R::OpensPort);
    let mut added = will.limits.difference(&was.limits);
    causes.when(added.any(|(host, ..)| !opens(host)), R::LimitsAccess);
    let mut gone = was.limits.difference(&will.limits);
    causes.when(
        gone.any(|(host, all, ..)| !all && will.hosts.contains(host)),
        R::OpensAccess,
    );
    Ok(())
}

fn of_preview(preview: &Preview, causes: &mut Causes) {
    for rollout in &preview.rollouts {
        let does = |action| rollout.actions.contains(&action);
        if does(RolloutAction::Scale)
            && rollout.replicas == Some(0)
            && rollout.from_replicas != Some(0)
        {
            causes.add(AskReason::Stops, Some(&rollout.workload));
        } else if does(RolloutAction::Roll) && rollout.downtime {
            causes.add(AskReason::Interrupts, Some(&rollout.workload));
        }
    }
    // New replicas always start without scratch space, so it is not lost data.
    causes.when(
        preview
            .data_loss
            .iter()
            .any(|loss| loss.kind != DataLossKind::EmptyDir),
        AskReason::LosesData,
    );
}

/// Whether a person must read `warning` before the plan is applied. The others say what the plan
/// does, or what a reason already says.
fn of_warning(warning: &Warning, causes: &mut Causes) {
    match warning {
        // The end of a limit on what pods send lets nobody in.
        Warning::NetworkPolicyRemoved {
            ingress_opened,
            egress_opened,
            ..
        } => {
            let opens = egress_opened.is_empty() || !ingress_opened.is_empty();
            causes.when(opens, AskReason::OpensAccess);
        }
        Warning::RemovesFinalizers { .. } => {
            causes.add(AskReason::Deletes, None);
            causes.add(AskReason::Warning, None);
        }
        Warning::SomeNodes { selected, .. } => causes.when(!selected, AskReason::Warning),
        Warning::IssuerShared { .. }
        | Warning::NodeCapacityUnknown
        | Warning::GatewaysUnknown
        | Warning::BuildsUnknown
        | Warning::NetworkPolicyUnknown
        | Warning::BuilderRoleUnknown
        | Warning::BuildsPermissionDenied
        | Warning::ReadWriteOnceShared { .. }
        | Warning::ReadWriteOncePodShared { .. }
        | Warning::MadeUnlisted { .. }
        | Warning::ClaimsUnlisted { .. }
        | Warning::StillUsed { .. }
        | Warning::UsersUnread { .. }
        | Warning::RightsMissing { .. }
        | Warning::ToolsPod { .. }
        | Warning::PermanentRedirect { .. }
        | Warning::RemovesCapabilities { .. }
        | Warning::PublicPortBlocked { .. }
        | Warning::PasswordOverHttp { .. }
        | Warning::CommandUnproven { .. }
        | Warning::Recreated { .. } => causes.add(AskReason::Warning, None),
        // `makesPublic` and `opensPort` stand for these two.
        Warning::HttpOnly { .. }
        | Warning::PublicPort { .. }
        | Warning::RestartNeeded { .. }
        | Warning::PodReplaced { .. }
        | Warning::ReloaderRestarts { .. }
        | Warning::TlsHostChanged { .. }
        | Warning::HttpsCertificate { .. }
        | Warning::OwnCertificate { .. }
        | Warning::ConfigNotRolledBack { .. }
        | Warning::StorageClassUnknown { .. }
        | Warning::DeletesDependents { .. }
        | Warning::ClaimDataMayBeLost { .. }
        | Warning::DeletesOwned { .. }
        | Warning::Stays { .. }
        | Warning::DebugContainerStays { .. }
        | Warning::DebugContainerReused { .. }
        | Warning::ToolsPodReused { .. }
        | Warning::DomainMoved { .. }
        | Warning::RouteDeleted { .. }
        | Warning::TaskImageCopied { .. }
        | Warning::DeletesProject(_) => {}
    }
}

/// Whether an operator runs `target` as a database or an object storage.
fn operated(target: &Target) -> bool {
    DatabaseProvider::of(&target.api_version, &target.kind).is_some()
        || is(target, &seaweedfs::SEAWEEDS)
}

fn is(target: &Target, read: &zeabur_modules::Read) -> bool {
    target.kind == read.kind && target.resource().group == read.group
}

/// The name to type: the project, the database, the bucket or the object storage that goes, or the
/// disk. A service that takes several disks asks for its own name.
fn type_name(project: &str, plan: &Plan, preview: &Preview) -> Option<String> {
    let project_goes = |w: &Warning| {
        matches!(
            w,
            Warning::DeletesProject(_) | Warning::RemovesFinalizers { .. }
        )
    };
    if plan.warnings.iter().any(project_goes) {
        return Some(project.to_owned());
    }
    let gone = || {
        plan.objects
            .iter()
            .filter(|o| matches!(o.write, Write::Delete { .. }))
            .map(|o| &o.target)
    };
    // The store before the buckets that go with it.
    let root = gone()
        .find(|t| operated(t))
        .or_else(|| gone().find(|t| is(t, &seaweedfs::BUCKETS)));
    if let Some(root) = root {
        return Some(root.name.clone());
    }
    let of_sets = preview
        .data_loss
        .iter()
        .find(|loss| loss.kind == DataLossKind::ClaimsOfStatefulSet)
        .and_then(|loss| loss.workload.as_ref());
    if let Some(set) = of_sets {
        return Some(set.name.clone());
    }
    let mut disks = gone().filter(|t| t.kind == "PersistentVolumeClaim");
    let disk = disks.next()?;
    let service = gone().find(|t| WorkloadKind::parse(&t.kind).is_some());
    match (disks.next(), service) {
        (Some(_), Some(service)) => Some(service.name.clone()),
        _ => Some(disk.name.clone()),
    }
}

fn removes_keys(object: &PlannedObject) -> bool {
    if !matches!(object.target.kind.as_str(), "ConfigMap" | "Secret") {
        return false;
    }
    matches!(object.write, Write::Delete { .. })
        || object.changes.iter().any(|change| {
            let map = change.path.split('.').next();
            change.after.is_none() && matches!(map, Some("data" | "binaryData" | "stringData"))
        })
}
