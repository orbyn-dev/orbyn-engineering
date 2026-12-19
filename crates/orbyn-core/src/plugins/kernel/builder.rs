//! Build-time registration and validation for the compiled Kernel registry.
//!
//! Building resolves every declared dependency, refuses duplicate identities and capabilities,
//! unsupported contract versions and cycles (naming the path), and fixes the disposal order. No
//! plugin factory runs here: activation is lazy, on the first request.

use std::any::Any;
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, RwLock};

#[cfg(test)]
use super::contract::ServiceKey;
use super::contract::{
    BuildResult, HOST_API, KernelPluginDescriptor, KernelPluginKind, QueryHandler, ReadQuery,
};
use super::registry::{Factory, Lifecycle, PluginRecord, Registry};

const MAX_ID_CHARS: usize = 96;
const MAX_VERSION_CHARS: usize = 32;
const MAX_REQUIRES: usize = 16;
/// Longest allowed dependency chain, counting the dependent and every plugin below it. Bounds
/// recursive activation, disposal and availability walks to a predictable stack budget.
pub(super) const MAX_DEPENDENCY_DEPTH: usize = 64;

struct PendingPlugin {
    descriptor: KernelPluginDescriptor,
    build: Factory,
    kind: KernelPluginKind,
}

/// Collects compiled plugins. Registration validates shape and identity; [`Self::build`] validates
/// the dependency graph and fixes the disposal order.
#[derive(Default)]
pub(crate) struct RegistryBuilder {
    plugins: Vec<PendingPlugin>,
    // Indexes keep registration linear as the capability count grows (the plain scans were O(N^2)).
    ids: HashMap<&'static str, ()>,
    providers: HashMap<&'static str, &'static str>,
    #[cfg(test)]
    disabled: Vec<&'static str>,
}

impl RegistryBuilder {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Registers a typed read query. The descriptor must provide exactly [`ReadQuery::KEY`] in the
    /// query's scope.
    pub(crate) fn register_query<Q: ReadQuery>(
        &mut self,
        descriptor: KernelPluginDescriptor,
        factory: impl Fn(&super::access::ServiceAccess<'_>) -> BuildResult<Box<dyn QueryHandler<Q>>>
        + Send
        + Sync
        + 'static,
    ) -> BuildResult<()> {
        if descriptor.provides != Q::KEY {
            return Err(format!(
                "plugin `{}` registers read query `{}` but its descriptor provides `{}`",
                descriptor.id,
                Q::KEY,
                descriptor.provides
            ));
        }
        if descriptor.scope != Q::SCOPE {
            return Err(format!(
                "plugin `{}` registers a {} read query but declares a {} scope",
                descriptor.id,
                Q::SCOPE.as_str(),
                descriptor.scope.as_str()
            ));
        }
        let build: Factory = Box::new(move |access| {
            let handler = factory(access)?;
            Ok(Arc::new(super::registry::QueryHandlerBox::<Q>(handler))
                as Arc<dyn Any + Send + Sync>)
        });
        self.push(PendingPlugin {
            descriptor,
            build,
            kind: KernelPluginKind::Query,
        })
    }

    /// Registers a typed service another plugin may require. `key.capability` must be the
    /// descriptor's provided capability.
    #[cfg(test)]
    pub(crate) fn register_service<S: Send + Sync + 'static>(
        &mut self,
        descriptor: KernelPluginDescriptor,
        key: &ServiceKey<S>,
        factory: impl Fn(&super::access::ServiceAccess<'_>) -> BuildResult<S> + Send + Sync + 'static,
    ) -> BuildResult<()> {
        if descriptor.provides != key.capability {
            return Err(format!(
                "plugin `{}` registers service `{}` but its descriptor provides `{}`",
                descriptor.id, key.capability, descriptor.provides
            ));
        }
        let build: Factory = Box::new(move |access| {
            let service = factory(access)?;
            Ok(Arc::new(service) as Arc<dyn Any + Send + Sync>)
        });
        self.push(PendingPlugin {
            descriptor,
            build,
            kind: KernelPluginKind::Service,
        })
    }

    /// Disables a registered plugin for this Kernel generation. Its dependents are blocked (never
    /// started) while other plugins continue normally. Validated at build.
    #[cfg(test)]
    pub(crate) fn disable(&mut self, plugin_id: &'static str) {
        self.disabled.push(plugin_id);
    }

    fn push(&mut self, pending: PendingPlugin) -> BuildResult<()> {
        validate_descriptor(&pending.descriptor)?;
        if self.ids.contains_key(pending.descriptor.id) {
            return Err(format!(
                "duplicate plugin id `{}` (also registered by `{}`)",
                pending.descriptor.id, pending.descriptor.id
            ));
        }
        if let Some(existing) = self.providers.get(pending.descriptor.provides) {
            return Err(format!(
                "capability `{}` already has a provider: plugin `{}`",
                pending.descriptor.provides, existing
            ));
        }
        self.ids.insert(pending.descriptor.id, ());
        self.providers
            .insert(pending.descriptor.provides, pending.descriptor.id);
        self.plugins.push(pending);
        Ok(())
    }

    /// Resolves capabilities and dependencies, refuses cycles and returns the runnable registry.
    /// Nothing is activated and no factory runs until the first call for that plugin.
    pub(crate) fn build(self) -> BuildResult<Registry> {
        let providers: HashMap<&'static str, usize> = self
            .plugins
            .iter()
            .enumerate()
            .map(|(index, plugin)| (plugin.descriptor.provides, index))
            .collect();
        let mut dependencies: Vec<Vec<usize>> = vec![Vec::new(); self.plugins.len()];
        for (index, plugin) in self.plugins.iter().enumerate() {
            for &required in plugin.descriptor.requires {
                let Some(&provider) = providers.get(required) else {
                    return Err(format!(
                        "plugin `{}` requires `{required}`, which no registered plugin provides",
                        plugin.descriptor.id
                    ));
                };
                if provider == index {
                    return Err(format!(
                        "plugin `{}` requires its own capability `{required}`",
                        plugin.descriptor.id
                    ));
                }
                if self.plugins[provider].kind == KernelPluginKind::Query {
                    return Err(format!(
                        "plugin `{}` requires `{required}`, which plugin `{}` provides as a query; only service capabilities can be required",
                        plugin.descriptor.id, self.plugins[provider].descriptor.id
                    ));
                }
                if self.plugins[provider].descriptor.scope != plugin.descriptor.scope {
                    return Err(format!(
                        "plugin `{}` ({}) requires `{required}` from plugin `{}` ({}); dependencies must share a scope",
                        plugin.descriptor.id,
                        plugin.descriptor.scope.as_str(),
                        self.plugins[provider].descriptor.id,
                        self.plugins[provider].descriptor.scope.as_str()
                    ));
                }
                if !dependencies[index].contains(&provider) {
                    dependencies[index].push(provider);
                }
            }
        }
        let names: Vec<&'static str> = self
            .plugins
            .iter()
            .map(|plugin| plugin.descriptor.id)
            .collect();
        let order = topological_order(&names, &dependencies)?;
        #[cfg(test)]
        let mut disabled = vec![false; self.plugins.len()];
        #[cfg(test)]
        for &id in &self.disabled {
            let Some(index) = names.iter().position(|name| *name == id) else {
                return Err(format!("cannot disable unknown plugin `{id}`"));
            };
            disabled[index] = true;
        }
        let records = self
            .plugins
            .into_iter()
            .enumerate()
            .map(|(index, plugin)| {
                #[cfg(test)]
                let state = if disabled[index] {
                    Lifecycle::Disabled
                } else {
                    Lifecycle::Registered
                };
                #[cfg(not(test))]
                let state = Lifecycle::Registered;
                PluginRecord {
                    descriptor: plugin.descriptor,
                    build: plugin.build,
                    kind: plugin.kind,
                    dependencies: dependencies[index].clone(),
                    state: Mutex::new(state),
                    ready: RwLock::new(None),
                }
            })
            .collect();
        // A dependent must be disposed before anything it requires. `order` lists dependencies
        // before dependents, so its reverse is the disposal order.
        let disposal_order = order.into_iter().rev().collect();
        Ok(Registry::from_parts(records, providers, disposal_order))
    }
}

fn validate_descriptor(descriptor: &KernelPluginDescriptor) -> BuildResult<()> {
    validate_identity(descriptor.id, "plugin id")?;
    validate_version(descriptor.version)?;
    if descriptor.host_api != HOST_API {
        return Err(format!(
            "plugin `{}` targets host API {}, but this build supports host API {HOST_API}",
            descriptor.id, descriptor.host_api
        ));
    }
    validate_identity(descriptor.provides, "capability")?;
    if descriptor.requires.len() > MAX_REQUIRES {
        return Err(format!(
            "plugin `{}` declares more than {MAX_REQUIRES} required capabilities",
            descriptor.id
        ));
    }
    let mut seen = Vec::with_capacity(descriptor.requires.len());
    for &required in descriptor.requires {
        validate_identity(required, "required capability")?;
        if required == descriptor.provides {
            return Err(format!(
                "plugin `{}` requires its own capability `{required}`",
                descriptor.id
            ));
        }
        if seen.contains(&required) {
            return Err(format!(
                "plugin `{}` lists required capability `{required}` twice",
                descriptor.id
            ));
        }
        seen.push(required);
    }
    Ok(())
}

fn validate_identity(value: &str, what: &str) -> BuildResult<()> {
    let valid = !value.is_empty()
        && value.len() <= MAX_ID_CHARS
        && value.starts_with(|c: char| c.is_ascii_alphanumeric())
        && value.ends_with(|c: char| c.is_ascii_alphanumeric())
        && value
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '-' | '_'));
    if valid {
        Ok(())
    } else {
        Err(format!(
            "{what} `{value}` must be at most {MAX_ID_CHARS} lowercase letters, digits, '.', '-' or '_', starting and ending with a letter or digit"
        ))
    }
}

fn validate_version(version: &str) -> BuildResult<()> {
    let valid = version.len() <= MAX_VERSION_CHARS
        && version.split('.').count() == 3
        && version.split('.').all(|part| {
            !part.is_empty()
                && part.len() <= 9
                && part.chars().all(|c| c.is_ascii_digit())
                && (part.len() == 1 || !part.starts_with('0'))
        });
    if valid {
        Ok(())
    } else {
        Err(format!(
            "plugin version `{version}` must be `major.minor.patch` with numeric parts"
        ))
    }
}

fn topological_order(
    names: &[&'static str],
    dependencies: &[Vec<usize>],
) -> BuildResult<Vec<usize>> {
    let count = names.len();
    let mut dependents = vec![Vec::new(); count];
    let mut indegree = vec![0usize; count];
    let mut depths = vec![1usize; count];
    for (node, deps) in dependencies.iter().enumerate() {
        indegree[node] = deps.len();
        for &dep in deps {
            dependents[dep].push(node);
        }
    }
    let mut ready: VecDeque<usize> = (0..count).filter(|&node| indegree[node] == 0).collect();
    let mut order = Vec::with_capacity(count);
    while let Some(node) = ready.pop_front() {
        if depths[node] > MAX_DEPENDENCY_DEPTH {
            return Err(format!(
                "plugin `{}` has a dependency chain depth of {}; the maximum is {MAX_DEPENDENCY_DEPTH}",
                names[node], depths[node]
            ));
        }
        order.push(node);
        for &dependent in &dependents[node] {
            depths[dependent] = depths[dependent].max(depths[node] + 1);
            indegree[dependent] -= 1;
            if indegree[dependent] == 0 {
                ready.push_back(dependent);
            }
        }
    }
    if order.len() != count {
        // Every node left by Kahn's algorithm has at least one dependency left with it, so
        // following remaining dependencies finds a cycle without recursing on graph depth.
        let mut remaining = vec![true; count];
        for &node in &order {
            remaining[node] = false;
        }
        let start = (0..count)
            .find(|&node| remaining[node])
            .expect("an unprocessed node remains when the order is short");
        let mut positions = vec![None; count];
        positions[start] = Some(0);
        let mut path = vec![start];
        let mut current = start;
        loop {
            let next = dependencies[current]
                .iter()
                .copied()
                .find(|&dep| remaining[dep])
                .expect("a node left by a cycle has a dependency left by it");
            if let Some(index) = positions[next] {
                let mut cycle: Vec<&'static str> =
                    path[index..].iter().map(|&node| names[node]).collect();
                cycle.push(names[next]);
                return Err(format!("dependency cycle: {}", cycle.join(" -> ")));
            }
            positions[next] = Some(path.len());
            path.push(next);
            current = next;
        }
    }
    Ok(order)
}
