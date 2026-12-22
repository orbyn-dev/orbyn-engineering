//! Bounded macOS Accessibility (`AXUIElement`) tree walker and action executor.
//! Never exposes raw `AXUIElementRef` / `CFTypeRef` pointers outside synchronous FFI calls.

use std::collections::HashMap;
use std::sync::Once;

use super::cf::{
    CFArrayRef, CFRelease, CFStringRef, CFTypeRef, Cf, accessibility_granted, ax_value_to_point,
    ax_value_to_size, cf_array_at, cf_array_len, cf_bool, cf_string, cf_to_bool, cf_to_i64,
    cf_to_string,
};
use crate::normalize::{
    DEFAULT_MAX_DEPTH, DEFAULT_MAX_ELEMENTS, is_secure_role, make_element_id, make_snapshot_id,
    normalize_rect, redact_element_value,
};
use crate::types::{AxAction, AxElement, AxTreeSnapshot, ComputerError, NativeWindow, Rect};

const MESSAGING_TIMEOUT_SECONDS: f32 = 0.25;
const MAX_WINDOWS: usize = 64;
const MAX_CHILDREN_PER_NODE: usize = 500;
const AX_WINDOW_NUMBER: &str = "AXWindowNumber";

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    fn AXUIElementCreateApplication(pid: i32) -> CFTypeRef;
    fn AXUIElementCreateSystemWide() -> CFTypeRef;
    fn AXUIElementSetMessagingTimeout(element: CFTypeRef, seconds: f32) -> i32;
    fn AXUIElementCopyAttributeValue(
        element: CFTypeRef,
        attribute: CFStringRef,
        value: *mut CFTypeRef,
    ) -> i32;
    fn AXUIElementSetAttributeValue(
        element: CFTypeRef,
        attribute: CFStringRef,
        value: CFTypeRef,
    ) -> i32;
    fn AXUIElementCopyActionNames(element: CFTypeRef, names: *mut CFArrayRef) -> i32;
    fn AXUIElementPerformAction(element: CFTypeRef, action: CFStringRef) -> i32;
    fn _AXUIElementGetWindow(element: CFTypeRef, out_window_id: *mut u32) -> i32;
}

/// Bounds every AX IPC call this process sends to `MESSAGING_TIMEOUT_SECONDS`.
fn bound_messaging_timeout() {
    static BOUND: Once = Once::new();
    BOUND.call_once(|| {
        // SAFETY: `AXUIElementCreateSystemWide` takes no arguments and returns a +1 CF object.
        if let Some(system) = Cf::owned(unsafe { AXUIElementCreateSystemWide() }) {
            // SAFETY: `system` is a live `AXUIElementRef`; sets client-side timeout only.
            unsafe {
                AXUIElementSetMessagingTimeout(system.as_ptr(), MESSAGING_TIMEOUT_SECONDS);
            }
        }
    });
}

fn copy_attribute(element: &Cf, name: &Cf) -> Option<Cf> {
    let mut value: CFTypeRef = std::ptr::null();
    // SAFETY: `element` and `name` are live CF objects; `value` is a valid out-pointer.
    let err = unsafe { AXUIElementCopyAttributeValue(element.as_ptr(), name.as_ptr(), &mut value) };
    if err != 0 {
        if !value.is_null() {
            // SAFETY: release any non-null +1 out-pointer returned despite error.
            unsafe { CFRelease(value) };
        }
        return None;
    }
    Cf::owned(value)
}

fn copy_attribute_named(element: &Cf, name: &str) -> Option<Cf> {
    let attr = cf_string(name)?;
    copy_attribute(element, &attr)
}

fn copy_action_names(element: &Cf) -> Vec<String> {
    let mut names_ptr: CFArrayRef = std::ptr::null();
    // SAFETY: `element` is a live `AXUIElementRef`; `names_ptr` is a valid out-pointer.
    let err = unsafe { AXUIElementCopyActionNames(element.as_ptr(), &mut names_ptr) };
    if err != 0 {
        if !names_ptr.is_null() {
            // SAFETY: release any non-null +1 out-pointer returned despite error.
            unsafe { CFRelease(names_ptr) };
        }
        return Vec::new();
    }
    let Some(array) = Cf::owned(names_ptr) else {
        return Vec::new();
    };
    let len = cf_array_len(&array);
    let mut actions = Vec::with_capacity(len);
    for i in 0..len {
        if let Some(name) = cf_array_at(&array, i).and_then(|v| cf_to_string(&v)) {
            actions.push(name);
        }
    }
    actions
}

fn create_app_element(pid: u32) -> Result<Cf, ComputerError> {
    if !accessibility_granted() {
        return Err(ComputerError::PermissionDenied {
            permission: "accessibility".to_string(),
            detail: "Accessibility permission is not granted".to_string(),
        });
    }
    bound_messaging_timeout();
    let pid_i32 = i32::try_from(pid)
        .map_err(|_| ComputerError::InvalidInput(format!("invalid pid {pid}")))?;
    // SAFETY: `AXUIElementCreateApplication` returns a new +1 `AXUIElementRef` or null.
    let app = Cf::owned(unsafe { AXUIElementCreateApplication(pid_i32) }).ok_or_else(|| {
        ComputerError::PlatformError(format!("failed to create AX app for pid {pid}"))
    })?;
    // SAFETY: `app` is a live `AXUIElementRef`; sets client-side messaging timeout.
    unsafe {
        AXUIElementSetMessagingTimeout(app.as_ptr(), MESSAGING_TIMEOUT_SECONDS);
    }
    Ok(app)
}

fn window_number(window: &Cf) -> Option<u64> {
    let mut cg_window_id: u32 = 0;
    // SAFETY: `window` is a live `AXUIElementRef` and `cg_window_id` is a valid writable out-pointer.
    if unsafe { _AXUIElementGetWindow(window.as_ptr(), &mut cg_window_id) } == 0 {
        return Some(u64::from(cg_window_id));
    }
    copy_attribute_named(window, AX_WINDOW_NUMBER)
        .and_then(|v| cf_to_i64(&v))
        .and_then(|n| u64::try_from(n).ok())
}

/// Locates the `AXUIElement` strictly matching `(pid, window_id)` via `_AXUIElementGetWindow` or
/// `AXWindowNumber`, returning [`ComputerError::WindowNotFound`] when no window matches.
fn find_window_element(pid: u32, window_id: u64) -> Result<Cf, ComputerError> {
    let app = create_app_element(pid)?;

    if let Some(windows_arr) = copy_attribute_named(&app, "AXWindows") {
        let count = cf_array_len(&windows_arr).min(MAX_WINDOWS);
        for idx in 0..count {
            let Some(win) = cf_array_at(&windows_arr, idx) else {
                continue;
            };
            if window_number(&win) == Some(window_id) {
                return Ok(win);
            }
        }
    }

    if let Some(focused) = copy_attribute_named(&app, "AXFocusedWindow")
        && window_number(&focused) == Some(window_id)
    {
        return Ok(focused);
    }

    Err(ComputerError::WindowNotFound(window_id))
}

struct AttrKeys {
    role: Cf,
    subrole: Cf,
    title: Cf,
    description: Cf,
    value: Cf,
    enabled: Cf,
    focused: Cf,
    position: Cf,
    size: Cf,
    children: Cf,
}

impl AttrKeys {
    fn new() -> Option<Self> {
        Some(Self {
            role: cf_string("AXRole")?,
            subrole: cf_string("AXSubrole")?,
            title: cf_string("AXTitle")?,
            description: cf_string("AXDescription")?,
            value: cf_string("AXValue")?,
            enabled: cf_string("AXEnabled")?,
            focused: cf_string("AXFocused")?,
            position: cf_string("AXPosition")?,
            size: cf_string("AXSize")?,
            children: cf_string("AXChildren")?,
        })
    }
}

struct WalkCtx {
    keys: AttrKeys,
    snapshot_id: String,
    window_bounds: Rect,
    max_elements: usize,
    max_depth: usize,
    elements: Vec<AxElement>,
    paths: HashMap<String, Vec<usize>>,
    truncated: bool,
    max_depth_reached: usize,
}

impl WalkCtx {
    fn visit(&mut self, node: &Cf, path: &mut Vec<usize>, depth: usize) -> Option<String> {
        if self.elements.len() >= self.max_elements {
            self.truncated = true;
            return None;
        }
        self.max_depth_reached = self.max_depth_reached.max(depth);

        let role = copy_attribute(node, &self.keys.role)
            .and_then(|v| cf_to_string(&v))
            .unwrap_or_else(|| "AXUnknown".to_string());
        let subrole = copy_attribute(node, &self.keys.subrole).and_then(|v| cf_to_string(&v));
        let title = copy_attribute(node, &self.keys.title)
            .and_then(|v| cf_to_string(&v))
            .filter(|s| !s.is_empty());
        let label = copy_attribute(node, &self.keys.description)
            .and_then(|v| cf_to_string(&v))
            .filter(|s| !s.is_empty());

        let is_secure = is_secure_role(&role) || subrole.as_deref().is_some_and(is_secure_role);
        let raw_value = if is_secure {
            None
        } else {
            copy_attribute(node, &self.keys.value).and_then(|v| cf_to_string(&v))
        };
        let value = redact_element_value(&role, is_secure, raw_value);

        let enabled = copy_attribute(node, &self.keys.enabled)
            .and_then(|v| cf_to_bool(&v))
            .unwrap_or(true);
        let focused = copy_attribute(node, &self.keys.focused)
            .and_then(|v| cf_to_bool(&v))
            .unwrap_or(false);

        let pos = copy_attribute(node, &self.keys.position).and_then(|v| ax_value_to_point(&v));
        let sz = copy_attribute(node, &self.keys.size).and_then(|v| ax_value_to_size(&v));
        let bounds = match (pos, sz) {
            (Some((x, y)), Some((w, h))) => {
                Some(normalize_rect(Rect::new(x, y, w, h), self.window_bounds))
            }
            _ => None,
        };

        let actions = copy_action_names(node);
        let elem_index = self.elements.len();
        let element_id = make_element_id(&self.snapshot_id, elem_index);
        self.paths.insert(element_id.clone(), path.clone());

        self.elements.push(AxElement {
            element_id: element_id.clone(),
            role,
            subrole,
            title,
            label,
            value,
            bounds,
            enabled,
            focused,
            is_secure,
            actions,
            depth,
            children: Vec::new(),
        });

        let mut child_ids = Vec::new();
        if let Some(children_arr) = copy_attribute(node, &self.keys.children) {
            let total_children = cf_array_len(&children_arr);
            if total_children > 0 && depth >= self.max_depth {
                self.truncated = true;
            } else {
                let capped = total_children.min(MAX_CHILDREN_PER_NODE);
                if total_children > MAX_CHILDREN_PER_NODE {
                    self.truncated = true;
                }
                for child_idx in 0..capped {
                    if self.elements.len() >= self.max_elements {
                        self.truncated = true;
                        break;
                    }
                    let Some(child) = cf_array_at(&children_arr, child_idx) else {
                        continue;
                    };
                    path.push(child_idx);
                    if let Some(cid) = self.visit(&child, path, depth + 1) {
                        child_ids.push(cid);
                    }
                    path.pop();
                }
            }
        }

        if let Some(entry) = self.elements.get_mut(elem_index) {
            entry.children = child_ids;
        }
        Some(element_id)
    }
}

/// Walks the bounded Accessibility tree of `window`, returning the snapshot and a pure-Rust
/// map of `element_id -> child_index_path` from the window root.
pub fn observe_ax_tree(
    window: &NativeWindow,
    max_elements: usize,
    max_depth: usize,
) -> Result<(AxTreeSnapshot, HashMap<String, Vec<usize>>), ComputerError> {
    let win_el = find_window_element(window.pid, window.id)?;
    let keys = AttrKeys::new().ok_or_else(|| {
        ComputerError::PlatformError("failed to allocate AX attribute keys".into())
    })?;
    let snapshot_id = make_snapshot_id();

    let mut ctx = WalkCtx {
        keys,
        snapshot_id: snapshot_id.clone(),
        window_bounds: window.bounds,
        max_elements: max_elements.clamp(1, DEFAULT_MAX_ELEMENTS),
        max_depth: max_depth.min(DEFAULT_MAX_DEPTH),
        elements: Vec::new(),
        paths: HashMap::new(),
        truncated: false,
        max_depth_reached: 0,
    };

    let mut path = Vec::new();
    ctx.visit(&win_el, &mut path, 0);

    let snapshot = AxTreeSnapshot {
        snapshot_id,
        window_id: window.id,
        elements: ctx.elements,
        truncated: ctx.truncated,
        max_depth_reached: ctx.max_depth_reached,
    };
    Ok((snapshot, ctx.paths))
}

/// Re-walks `path` from the target window root and executes `action` via AX APIs.
pub fn perform_ax_action(
    pid: u32,
    window_id: u64,
    path: &[usize],
    action: &AxAction,
) -> Result<(), ComputerError> {
    let mut current = find_window_element(pid, window_id)?;
    let children_key = cf_string("AXChildren")
        .ok_or_else(|| ComputerError::PlatformError("failed to create AXChildren key".into()))?;

    for &child_idx in path {
        let children = copy_attribute(&current, &children_key).ok_or_else(|| {
            ComputerError::PlatformError("AX element path no longer has children".to_string())
        })?;
        current = cf_array_at(&children, child_idx).ok_or_else(|| {
            ComputerError::PlatformError(format!(
                "AX child index {child_idx} out of bounds during action replay"
            ))
        })?;
    }

    match action {
        AxAction::Press => perform_named_action(&current, "AXPress"),
        AxAction::ShowMenu => perform_named_action(&current, "AXShowMenu"),
        AxAction::Raise => perform_named_action(&current, "AXRaise"),
        AxAction::Increment => perform_named_action(&current, "AXIncrement"),
        AxAction::Decrement => perform_named_action(&current, "AXDecrement"),
        AxAction::ScrollToVisible => perform_named_action(&current, "AXScrollToVisible"),
        AxAction::Focus => {
            let attr = cf_string("AXFocused")
                .ok_or_else(|| ComputerError::PlatformError("failed to create AXFocused".into()))?;
            let val = cf_bool(true)
                .ok_or_else(|| ComputerError::PlatformError("failed to create CFBoolean".into()))?;
            set_attribute(&current, &attr, &val)
        }
        AxAction::SetValue { value } => {
            let attr = cf_string("AXValue")
                .ok_or_else(|| ComputerError::PlatformError("failed to create AXValue".into()))?;
            let val = cf_string(value)
                .ok_or_else(|| ComputerError::PlatformError("failed to create CFString".into()))?;
            set_attribute(&current, &attr, &val)
        }
    }
}

fn perform_named_action(element: &Cf, action_name: &str) -> Result<(), ComputerError> {
    let cf_action = cf_string(action_name)
        .ok_or_else(|| ComputerError::PlatformError(format!("failed to create {action_name}")))?;
    // SAFETY: `element` and `cf_action` are live CoreFoundation references.
    let err = unsafe { AXUIElementPerformAction(element.as_ptr(), cf_action.as_ptr()) };
    if err != 0 {
        return Err(ComputerError::PlatformError(format!(
            "AXUIElementPerformAction({action_name}) failed with AXError {err}"
        )));
    }
    Ok(())
}

fn set_attribute(element: &Cf, attr: &Cf, value: &Cf) -> Result<(), ComputerError> {
    // SAFETY: `element`, `attr`, and `value` are live CoreFoundation references.
    let err =
        unsafe { AXUIElementSetAttributeValue(element.as_ptr(), attr.as_ptr(), value.as_ptr()) };
    if err != 0 {
        return Err(ComputerError::PlatformError(format!(
            "AXUIElementSetAttributeValue failed with AXError {err}"
        )));
    }
    Ok(())
}

/// Best-effort AXRaise on the target window element.
pub fn raise_window_ax(pid: u32, window_id: u64) -> Result<(), ComputerError> {
    let win = find_window_element(pid, window_id)?;
    perform_named_action(&win, "AXRaise")
}

/// Reads the string `AXValue` of the focused UI element of `pid`, returning `None` if Accessibility
/// is unavailable or if the focused element is a secure/password field.
pub fn read_focused_element_value(pid: u32) -> Option<String> {
    if !accessibility_granted() {
        return None;
    }
    let app = create_app_element(pid).ok()?;
    let focused = copy_attribute_named(&app, "AXFocusedUIElement")?;
    let role = copy_attribute_named(&focused, "AXRole")
        .and_then(|v| cf_to_string(&v))
        .unwrap_or_default();
    let subrole = copy_attribute_named(&focused, "AXSubrole").and_then(|v| cf_to_string(&v));
    if is_secure_role(&role) || subrole.as_deref().is_some_and(is_secure_role) {
        return None;
    }
    copy_attribute_named(&focused, "AXValue").and_then(|v| cf_to_string(&v))
}

/// Inspects the currently focused UI element's accessibility metadata (`role`, `subrole`,
/// `title`, `label`) without ever reading `AXValue`. Returns `Ok(None)` when Accessibility is
/// unavailable or no element is focused so callers can fail closed cleanly.
pub fn focused_element_metadata(pid: Option<u32>) -> Result<Option<AxElement>, ComputerError> {
    if !accessibility_granted() {
        return Ok(None);
    }
    bound_messaging_timeout();
    let root = match pid {
        Some(pid) => create_app_element(pid)?,
        None => {
            // SAFETY: `AXUIElementCreateSystemWide` takes no arguments and returns a +1 CF object.
            let Some(sys) = Cf::owned(unsafe { AXUIElementCreateSystemWide() }) else {
                return Ok(None);
            };
            sys
        }
    };
    let Some(focused) = copy_attribute_named(&root, "AXFocusedUIElement") else {
        return Ok(None);
    };
    let role = copy_attribute_named(&focused, "AXRole")
        .and_then(|v| cf_to_string(&v))
        .unwrap_or_else(|| "AXUnknown".to_string());
    let subrole = copy_attribute_named(&focused, "AXSubrole").and_then(|v| cf_to_string(&v));
    let title = copy_attribute_named(&focused, "AXTitle")
        .and_then(|v| cf_to_string(&v))
        .filter(|s| !s.is_empty());
    let label = copy_attribute_named(&focused, "AXDescription")
        .and_then(|v| cf_to_string(&v))
        .filter(|s| !s.is_empty());
    let is_secure = is_secure_role(&role) || subrole.as_deref().is_some_and(is_secure_role);
    Ok(Some(AxElement {
        element_id: String::new(),
        role,
        subrole,
        title,
        label,
        value: None,
        bounds: None,
        enabled: true,
        focused: true,
        is_secure,
        actions: Vec::new(),
        depth: 0,
        children: Vec::new(),
    }))
}
