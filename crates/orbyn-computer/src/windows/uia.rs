#![cfg(windows)]

use std::collections::HashMap;
use std::ffi::c_void;

use windows::Win32::Foundation::{HWND, RPC_E_CHANGED_MODE, S_FALSE, S_OK};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, ExpandCollapseState_Collapsed, IUIAutomation, IUIAutomationElement,
    IUIAutomationExpandCollapsePattern, IUIAutomationInvokePattern, IUIAutomationRangeValuePattern,
    IUIAutomationScrollItemPattern, IUIAutomationTogglePattern, IUIAutomationTreeWalker,
    IUIAutomationValuePattern, UIA_AppBarControlTypeId as UIA_APP_BAR,
    UIA_ButtonControlTypeId as UIA_BUTTON, UIA_CONTROLTYPE_ID,
    UIA_CalendarControlTypeId as UIA_CALENDAR, UIA_CheckBoxControlTypeId as UIA_CHECK_BOX,
    UIA_ComboBoxControlTypeId as UIA_COMBO_BOX, UIA_CustomControlTypeId as UIA_CUSTOM,
    UIA_DataGridControlTypeId as UIA_DATA_GRID, UIA_DataItemControlTypeId as UIA_DATA_ITEM,
    UIA_DocumentControlTypeId as UIA_DOCUMENT, UIA_EditControlTypeId as UIA_EDIT,
    UIA_ExpandCollapsePatternId, UIA_GroupControlTypeId as UIA_GROUP,
    UIA_HeaderControlTypeId as UIA_HEADER, UIA_HeaderItemControlTypeId as UIA_HEADER_ITEM,
    UIA_HyperlinkControlTypeId as UIA_HYPERLINK, UIA_ImageControlTypeId as UIA_IMAGE,
    UIA_InvokePatternId, UIA_ListControlTypeId as UIA_LIST,
    UIA_ListItemControlTypeId as UIA_LIST_ITEM, UIA_MenuBarControlTypeId as UIA_MENU_BAR,
    UIA_MenuControlTypeId as UIA_MENU, UIA_MenuItemControlTypeId as UIA_MENU_ITEM,
    UIA_PaneControlTypeId as UIA_PANE, UIA_ProgressBarControlTypeId as UIA_PROGRESS_BAR,
    UIA_RadioButtonControlTypeId as UIA_RADIO_BUTTON, UIA_RangeValuePatternId,
    UIA_ScrollBarControlTypeId as UIA_SCROLL_BAR, UIA_ScrollItemPatternId,
    UIA_SemanticZoomControlTypeId as UIA_SEMANTIC_ZOOM,
    UIA_SeparatorControlTypeId as UIA_SEPARATOR, UIA_SliderControlTypeId as UIA_SLIDER,
    UIA_SpinnerControlTypeId as UIA_SPINNER, UIA_SplitButtonControlTypeId as UIA_SPLIT_BUTTON,
    UIA_StatusBarControlTypeId as UIA_STATUS_BAR, UIA_TabControlTypeId as UIA_TAB,
    UIA_TabItemControlTypeId as UIA_TAB_ITEM, UIA_TableControlTypeId as UIA_TABLE,
    UIA_TextControlTypeId as UIA_TEXT, UIA_ThumbControlTypeId as UIA_THUMB,
    UIA_TitleBarControlTypeId as UIA_TITLE_BAR, UIA_TogglePatternId,
    UIA_ToolBarControlTypeId as UIA_TOOL_BAR, UIA_ToolTipControlTypeId as UIA_TOOL_TIP,
    UIA_TreeControlTypeId as UIA_TREE, UIA_TreeItemControlTypeId as UIA_TREE_ITEM,
    UIA_ValuePatternId, UIA_WindowControlTypeId as UIA_WINDOW,
};
use windows::core::BSTR;

use crate::normalize::{
    DEFAULT_MAX_DEPTH, DEFAULT_MAX_ELEMENTS, is_secure_role, make_element_id, make_snapshot_id,
    normalize_rect, redact_element_value,
};
use crate::types::{AxAction, AxElement, AxTreeSnapshot, ComputerError, Rect};

/// RAII guard that initializes COM as MTA on the current blocking thread and uninitializes on drop.
pub(crate) struct ComGuard {
    should_uninit: bool,
}

impl ComGuard {
    pub(crate) fn new() -> Result<Self, ComputerError> {
        // SAFETY: `CoInitializeEx(None, COINIT_MULTITHREADED)` initializes COM for the calling
        // thread; `CoUninitialize` is called on drop only when initialization succeeded.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr == S_OK || hr == S_FALSE {
            Ok(Self {
                should_uninit: true,
            })
        } else if hr == RPC_E_CHANGED_MODE {
            Ok(Self {
                should_uninit: false,
            })
        } else {
            Err(ComputerError::PlatformError(format!(
                "CoInitializeEx failed: {hr:?}"
            )))
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            // SAFETY: Matches the successful `CoInitializeEx` on this exact thread.
            unsafe {
                CoUninitialize();
            }
        }
    }
}

pub(crate) fn snapshot_window_tree(
    window_id: u64,
    window_bounds: Rect,
    max_elements: usize,
    max_depth: usize,
) -> Result<(AxTreeSnapshot, HashMap<String, Vec<usize>>), ComputerError> {
    let _com = ComGuard::new()?;
    let uia = create_uia()?;
    let hwnd = HWND(window_id as usize as *mut c_void);

    // SAFETY: `uia` is a valid `IUIAutomation` COM pointer and `hwnd` is a window handle.
    let root = unsafe { uia.ElementFromHandle(hwnd) }
        .map_err(|err| ComputerError::PlatformError(format!("ElementFromHandle failed: {err}")))?;
    // SAFETY: `uia` is valid and returns the standard control-view tree walker.
    let walker = unsafe { uia.ControlViewWalker() }
        .map_err(|err| ComputerError::PlatformError(format!("ControlViewWalker failed: {err}")))?;

    let snapshot_id = make_snapshot_id();
    let max_elements = max_elements.clamp(1, DEFAULT_MAX_ELEMENTS);
    let max_depth = max_depth.min(DEFAULT_MAX_DEPTH);

    let mut ctx = WalkContext {
        walker,
        window_bounds,
        snapshot_id: snapshot_id.clone(),
        max_elements,
        max_depth,
        elements: Vec::new(),
        paths: HashMap::new(),
        truncated: false,
        max_depth_reached: 0,
    };

    let mut path = Vec::new();
    let _ = walk_element(&mut ctx, &root, 0, &mut path);

    let snapshot = AxTreeSnapshot {
        snapshot_id,
        window_id,
        elements: ctx.elements,
        truncated: ctx.truncated,
        max_depth_reached: ctx.max_depth_reached,
    };

    Ok((snapshot, ctx.paths))
}

pub(crate) fn perform_uia_action(
    window_id: u64,
    path: &[usize],
    action: &AxAction,
) -> Result<(), ComputerError> {
    let _com = ComGuard::new()?;
    let uia = create_uia()?;
    let hwnd = HWND(window_id as usize as *mut c_void);

    // SAFETY: `uia` is valid and `hwnd` is the target window handle.
    let root = unsafe { uia.ElementFromHandle(hwnd) }
        .map_err(|err| ComputerError::PlatformError(format!("ElementFromHandle failed: {err}")))?;
    // SAFETY: `uia` is valid and returns the standard control-view tree walker.
    let walker = unsafe { uia.ControlViewWalker() }
        .map_err(|err| ComputerError::PlatformError(format!("ControlViewWalker failed: {err}")))?;

    let elem = resolve_element_by_path(&walker, root, path)?;

    match action {
        AxAction::Press => invoke_press(&elem),
        AxAction::SetValue { value } => {
            // SAFETY: Queries `ValuePattern` on the resolved live COM element.
            let pattern: IUIAutomationValuePattern =
                unsafe { elem.GetCurrentPatternAs(UIA_ValuePatternId) }.map_err(|err| {
                    ComputerError::PlatformError(format!(
                        "element does not support ValuePattern: {err}"
                    ))
                })?;
            let bstr = BSTR::from(value.as_str());
            // SAFETY: `pattern` is live and `bstr` is a valid BSTR reference.
            unsafe { pattern.SetValue(&bstr) }
                .map_err(|err| ComputerError::PlatformError(format!("SetValue failed: {err}")))
        }
        AxAction::Focus | AxAction::Raise => {
            // SAFETY: `elem` is a live UIA element.
            unsafe { elem.SetFocus() }
                .map_err(|err| ComputerError::PlatformError(format!("SetFocus failed: {err}")))
        }
        AxAction::ShowMenu => {
            // SAFETY: Probing ExpandCollapsePattern on a live UIA element.
            if let Ok(pattern) = unsafe {
                elem.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
                    UIA_ExpandCollapsePatternId,
                )
            } {
                // SAFETY: `pattern` is a live ExpandCollapsePattern COM interface.
                return unsafe { pattern.Expand() }
                    .map_err(|err| ComputerError::PlatformError(format!("Expand failed: {err}")));
            }
            invoke_press(&elem)
        }
        AxAction::Increment => step_range_value(&elem, 1.0),
        AxAction::Decrement => step_range_value(&elem, -1.0),
        AxAction::ScrollToVisible => {
            // SAFETY: Queries `ScrollItemPattern` on the live UIA element.
            let pattern: IUIAutomationScrollItemPattern =
                unsafe { elem.GetCurrentPatternAs(UIA_ScrollItemPatternId) }.map_err(|err| {
                    ComputerError::PlatformError(format!(
                        "element does not support ScrollItemPattern: {err}"
                    ))
                })?;
            // SAFETY: `pattern` is a live ScrollItemPattern COM interface.
            unsafe { pattern.ScrollIntoView() }.map_err(|err| {
                ComputerError::PlatformError(format!("ScrollIntoView failed: {err}"))
            })
        }
    }
}

/// Reads the current value of the focused UIA element for paste consumption checks.
/// Returns `None` for password/secure fields so sensitive text is never exposed.
pub(crate) fn focused_element_value() -> Option<String> {
    let _com = ComGuard::new().ok()?;
    let uia = create_uia().ok()?;
    // SAFETY: `uia` is a valid COM object initialized on this thread.
    let elem = unsafe { uia.GetFocusedElement() }.ok()?;
    // SAFETY: Reading control type and password flag on a live UIA element.
    let role = unsafe { elem.CurrentControlType() }
        .map(control_type_to_role)
        .unwrap_or("Unknown");
    // SAFETY: `CurrentIsPassword` reads a boolean property on the live element.
    let is_password = unsafe { elem.CurrentIsPassword() }
        .map(|b| b.as_bool())
        .unwrap_or(false);
    if is_password || is_secure_role(role) {
        return None;
    }
    // SAFETY: Queries `ValuePattern` on the live non-secure element.
    let pattern: IUIAutomationValuePattern =
        unsafe { elem.GetCurrentPatternAs(UIA_ValuePatternId) }.ok()?;
    // SAFETY: Reads the current BSTR value from the live pattern.
    let raw = unsafe { pattern.CurrentValue() }.ok()?.to_string();
    redact_element_value(role, is_password, Some(raw))
}

struct WalkContext {
    walker: IUIAutomationTreeWalker,
    window_bounds: Rect,
    snapshot_id: String,
    max_elements: usize,
    max_depth: usize,
    elements: Vec<AxElement>,
    paths: HashMap<String, Vec<usize>>,
    truncated: bool,
    max_depth_reached: usize,
}

fn walk_element(
    ctx: &mut WalkContext,
    elem: &IUIAutomationElement,
    depth: usize,
    path: &mut Vec<usize>,
) -> Option<String> {
    if ctx.elements.len() >= ctx.max_elements {
        ctx.truncated = true;
        return None;
    }

    ctx.max_depth_reached = ctx.max_depth_reached.max(depth);
    let idx = ctx.elements.len();
    let element_id = make_element_id(&ctx.snapshot_id, idx);
    ctx.paths.insert(element_id.clone(), path.clone());

    let node = read_element(elem, &element_id, depth, ctx.window_bounds);
    ctx.elements.push(node);

    if depth >= ctx.max_depth {
        // SAFETY: Checks whether a child exists to report truncation accurately.
        if unsafe { ctx.walker.GetFirstChildElement(elem) }.is_ok() {
            ctx.truncated = true;
        }
        return Some(element_id);
    }

    let mut child_ids = Vec::new();
    // SAFETY: `ctx.walker` and `elem` are live COM objects on the current thread.
    let mut current_child = unsafe { ctx.walker.GetFirstChildElement(elem) }.ok();
    let mut child_index = 0_usize;

    while let Some(child) = current_child {
        if ctx.elements.len() >= ctx.max_elements {
            ctx.truncated = true;
            break;
        }
        path.push(child_index);
        if let Some(child_id) = walk_element(ctx, &child, depth + 1, path) {
            child_ids.push(child_id);
        }
        path.pop();
        child_index += 1;

        // SAFETY: `ctx.walker` and `child` are live COM objects on the current thread.
        current_child = unsafe { ctx.walker.GetNextSiblingElement(&child) }.ok();
    }

    if let Some(entry) = ctx.elements.get_mut(idx) {
        entry.children = child_ids;
    }

    Some(element_id)
}

fn read_element(
    elem: &IUIAutomationElement,
    element_id: &str,
    depth: usize,
    window_bounds: Rect,
) -> AxElement {
    // SAFETY: All `Current*` calls read properties on the live COM element `elem`.
    let role = unsafe { elem.CurrentControlType() }
        .map(control_type_to_role)
        .unwrap_or("Unknown")
        .to_string();

    // SAFETY: Reads the element's accessible name as a BSTR.
    let name = unsafe { elem.CurrentName() }
        .ok()
        .map(|s| s.to_string())
        .filter(|s| !s.is_empty());

    // SAFETY: Reads enabled state on the live element.
    let enabled = unsafe { elem.CurrentIsEnabled() }
        .map(|b| b.as_bool())
        .unwrap_or(true);
    // SAFETY: Reads keyboard focus state on the live element.
    let focused = unsafe { elem.CurrentHasKeyboardFocus() }
        .map(|b| b.as_bool())
        .unwrap_or(false);
    // SAFETY: Reads `UIA_IsPasswordPropertyId` on the live element.
    let is_password = unsafe { elem.CurrentIsPassword() }
        .map(|b| b.as_bool())
        .unwrap_or(false);
    let is_secure = is_password || is_secure_role(&role);

    let raw_value = if is_secure {
        None
    } else {
        // SAFETY: Queries `ValuePattern` on the live non-secure element.
        unsafe { elem.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) }
            .ok()
            .and_then(|pattern| {
                // SAFETY: Reads the BSTR value from the live pattern.
                unsafe { pattern.CurrentValue() }
                    .ok()
                    .map(|v| v.to_string())
            })
    };
    let value = redact_element_value(&role, is_password, raw_value);

    // SAFETY: Reads the screen bounding rectangle of the live element.
    let bounds = unsafe { elem.CurrentBoundingRectangle() }.ok().map(|r| {
        let rect = Rect::new(
            r.left as f64,
            r.top as f64,
            (r.right - r.left).max(0) as f64,
            (r.bottom - r.top).max(0) as f64,
        );
        normalize_rect(rect, window_bounds)
    });

    let actions = collect_supported_actions(elem);

    AxElement {
        element_id: element_id.to_string(),
        role,
        subrole: None,
        title: name.clone(),
        label: name,
        value,
        bounds,
        enabled,
        focused,
        is_secure,
        actions,
        depth,
        children: Vec::new(),
    }
}

fn collect_supported_actions(elem: &IUIAutomationElement) -> Vec<String> {
    let mut actions = vec!["focus".to_string()];
    // SAFETY: Probing supported UIA patterns on a live element is read-only.
    if unsafe { elem.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) }
        .is_ok()
    {
        actions.push("press".to_string());
    }
    // SAFETY: Probing `ValuePattern` on a live element.
    if unsafe { elem.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) }.is_ok()
    {
        actions.push("set_value".to_string());
    }
    // SAFETY: Probing `TogglePattern` on a live element.
    if unsafe { elem.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId) }
        .is_ok()
    {
        actions.push("toggle".to_string());
    }
    // SAFETY: Probing `ExpandCollapsePattern` on a live element.
    if unsafe {
        elem.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId)
    }
    .is_ok()
    {
        actions.push("expand_collapse".to_string());
    }
    // SAFETY: Probing `ScrollItemPattern` on a live element.
    if unsafe {
        elem.GetCurrentPatternAs::<IUIAutomationScrollItemPattern>(UIA_ScrollItemPatternId)
    }
    .is_ok()
    {
        actions.push("scroll_to_visible".to_string());
    }
    // SAFETY: Probing `RangeValuePattern` on a live element.
    if unsafe {
        elem.GetCurrentPatternAs::<IUIAutomationRangeValuePattern>(UIA_RangeValuePatternId)
    }
    .is_ok()
    {
        actions.push("increment".to_string());
        actions.push("decrement".to_string());
    }
    actions
}

fn resolve_element_by_path(
    walker: &IUIAutomationTreeWalker,
    root: IUIAutomationElement,
    path: &[usize],
) -> Result<IUIAutomationElement, ComputerError> {
    let mut current = root;
    for (depth, &child_idx) in path.iter().enumerate() {
        // SAFETY: `walker` and `current` are live COM objects on the current thread.
        let mut child = unsafe { walker.GetFirstChildElement(&current) }.map_err(|err| {
            ComputerError::PlatformError(format!(
                "UIA element path invalid at depth {depth} (no children): {err}"
            ))
        })?;
        for step in 0..child_idx {
            // SAFETY: `walker` and `child` are live COM objects on the current thread.
            child = unsafe { walker.GetNextSiblingElement(&child) }.map_err(|err| {
                ComputerError::PlatformError(format!(
                    "UIA element path invalid at depth {depth}, sibling {step}: {err}"
                ))
            })?;
        }
        current = child;
    }
    Ok(current)
}

fn invoke_press(elem: &IUIAutomationElement) -> Result<(), ComputerError> {
    // SAFETY: Queries `InvokePattern` on the live UIA element.
    if let Ok(pattern) =
        unsafe { elem.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) }
    {
        // SAFETY: `pattern` is a live `IUIAutomationInvokePattern`.
        return unsafe { pattern.Invoke() }
            .map_err(|err| ComputerError::PlatformError(format!("Invoke failed: {err}")));
    }

    // SAFETY: Queries `TogglePattern` on the live UIA element.
    if let Ok(pattern) =
        unsafe { elem.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId) }
    {
        // SAFETY: `pattern` is a live `IUIAutomationTogglePattern`.
        return unsafe { pattern.Toggle() }
            .map_err(|err| ComputerError::PlatformError(format!("Toggle failed: {err}")));
    }

    // SAFETY: Queries `ExpandCollapsePattern` on the live UIA element.
    if let Ok(pattern) = unsafe {
        elem.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId)
    } {
        // SAFETY: Reads the current expand/collapse state on the live pattern.
        let state = unsafe { pattern.CurrentExpandCollapseState() }.map_err(|err| {
            ComputerError::PlatformError(format!("CurrentExpandCollapseState failed: {err}"))
        })?;
        if state == ExpandCollapseState_Collapsed {
            // SAFETY: `pattern` is live and currently collapsed.
            return unsafe { pattern.Expand() }
                .map_err(|err| ComputerError::PlatformError(format!("Expand failed: {err}")));
        }
        // SAFETY: `pattern` is live and currently expanded/partially expanded.
        return unsafe { pattern.Collapse() }
            .map_err(|err| ComputerError::PlatformError(format!("Collapse failed: {err}")));
    }

    Err(ComputerError::PlatformError(
        "element does not support Invoke, Toggle, or ExpandCollapse pattern".to_string(),
    ))
}

fn step_range_value(elem: &IUIAutomationElement, direction: f64) -> Result<(), ComputerError> {
    // SAFETY: Queries `RangeValuePattern` on the live UIA element.
    let pattern: IUIAutomationRangeValuePattern = unsafe {
        elem.GetCurrentPatternAs(UIA_RangeValuePatternId)
    }
    .map_err(|err| {
        ComputerError::PlatformError(format!("element does not support RangeValuePattern: {err}"))
    })?;

    // SAFETY: Reads numeric range properties from the live `RangeValuePattern`.
    let current = unsafe { pattern.CurrentValue() }
        .map_err(|err| ComputerError::PlatformError(format!("CurrentValue failed: {err}")))?;
    // SAFETY: Reads small-change step from the live `RangeValuePattern`.
    let step = unsafe { pattern.CurrentSmallChange() }
        .ok()
        .filter(|s| s.is_finite() && *s > 0.0)
        .unwrap_or(1.0);
    // SAFETY: Reads minimum bound from the live `RangeValuePattern`.
    let min = unsafe { pattern.CurrentMinimum() }.unwrap_or(f64::NEG_INFINITY);
    // SAFETY: Reads maximum bound from the live `RangeValuePattern`.
    let max = unsafe { pattern.CurrentMaximum() }.unwrap_or(f64::INFINITY);

    let next = (current + direction * step).clamp(min, max);
    // SAFETY: Updates the numeric value on the live `RangeValuePattern`.
    unsafe { pattern.SetValue(next) }
        .map_err(|err| ComputerError::PlatformError(format!("RangeValue SetValue failed: {err}")))
}

fn create_uia() -> Result<IUIAutomation, ComputerError> {
    // SAFETY: COM is initialized on the current thread by `ComGuard`, and `CUIAutomation` is the
    // standard in-process UI Automation CLSID.
    unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }
        .map_err(|err| ComputerError::PlatformError(format!("CoCreateInstance(UIA) failed: {err}")))
}

fn control_type_to_role(control_type: UIA_CONTROLTYPE_ID) -> &'static str {
    match control_type {
        UIA_APP_BAR => "AppBar",
        UIA_BUTTON => "Button",
        UIA_CALENDAR => "Calendar",
        UIA_CHECK_BOX => "CheckBox",
        UIA_COMBO_BOX => "ComboBox",
        UIA_CUSTOM => "Custom",
        UIA_DATA_GRID => "DataGrid",
        UIA_DATA_ITEM => "DataItem",
        UIA_DOCUMENT => "Document",
        UIA_EDIT => "Edit",
        UIA_GROUP => "Group",
        UIA_HEADER => "Header",
        UIA_HEADER_ITEM => "HeaderItem",
        UIA_HYPERLINK => "Hyperlink",
        UIA_IMAGE => "Image",
        UIA_LIST => "List",
        UIA_LIST_ITEM => "ListItem",
        UIA_MENU_BAR => "MenuBar",
        UIA_MENU => "Menu",
        UIA_MENU_ITEM => "MenuItem",
        UIA_PANE => "Pane",
        UIA_PROGRESS_BAR => "ProgressBar",
        UIA_RADIO_BUTTON => "RadioButton",
        UIA_SCROLL_BAR => "ScrollBar",
        UIA_SEMANTIC_ZOOM => "SemanticZoom",
        UIA_SEPARATOR => "Separator",
        UIA_SLIDER => "Slider",
        UIA_SPINNER => "Spinner",
        UIA_SPLIT_BUTTON => "SplitButton",
        UIA_STATUS_BAR => "StatusBar",
        UIA_TAB => "Tab",
        UIA_TAB_ITEM => "TabItem",
        UIA_TABLE => "Table",
        UIA_TEXT => "Text",
        UIA_THUMB => "Thumb",
        UIA_TITLE_BAR => "TitleBar",
        UIA_TOOL_BAR => "ToolBar",
        UIA_TOOL_TIP => "ToolTip",
        UIA_TREE => "Tree",
        UIA_TREE_ITEM => "TreeItem",
        UIA_WINDOW => "Window",
        _ => "Unknown",
    }
}
