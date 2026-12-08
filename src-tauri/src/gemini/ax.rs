//! Thin safe wrapper over the macOS Accessibility API (AXUIElement).

use std::ffi::c_void;
use std::ptr;

use accessibility_sys::*;
use core_foundation::array::{CFArray, CFArrayRef};
use core_foundation::base::{CFGetTypeID, CFRelease, CFRetain, CFType, CFTypeRef, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::CFDictionary;
use core_foundation::number::CFNumber;
use core_foundation::string::CFString;

pub struct El(AXUIElementRef);

// AXUIElementRef is a CFType; retain/release are thread-safe. GCode only uses elements on
// the driver thread, but the type must be movable into it.
unsafe impl Send for El {}

impl Drop for El {
    fn drop(&mut self) {
        unsafe { CFRelease(self.0 as CFTypeRef) }
    }
}

impl Clone for El {
    fn clone(&self) -> Self {
        unsafe { CFRetain(self.0 as CFTypeRef) };
        El(self.0)
    }
}

impl std::fmt::Debug for El {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "El({:p})", self.0)
    }
}

/// Attributes fetched in one IPC round trip for every node.
const BATCH: &[&str] = &[
    "AXRole",
    "AXSubrole",
    "AXIdentifier",
    "AXTitle",
    "AXDescription",
    "AXValue",
    "AXHelp",
    "AXSelected",
    "AXEnabled",
    "AXChildren",
];

#[derive(Clone, Debug, Default)]
pub struct Node {
    pub role: String,
    pub subrole: String,
    pub id: String,
    pub title: String,
    pub desc: String,
    pub value: String,
    pub help: String,
    pub selected: bool,
    pub enabled: bool,
}

impl Node {
    pub fn is(&self, role: &str) -> bool {
        self.role == role
    }
}

#[derive(Clone, Debug)]
pub struct Tree {
    pub node: Node,
    pub el: El,
    pub kids: Vec<Tree>,
}

impl Tree {
    /// Depth-first search.
    pub fn find(&self, pred: &dyn Fn(&Node) -> bool) -> Option<&Tree> {
        if pred(&self.node) {
            return Some(self);
        }
        self.kids.iter().find_map(|k| k.find(pred))
    }

    pub fn find_all<'a>(&'a self, pred: &dyn Fn(&Node) -> bool, out: &mut Vec<&'a Tree>) {
        if pred(&self.node) {
            out.push(self);
        }
        for k in &self.kids {
            k.find_all(pred, out);
        }
    }

    pub fn all(&self, pred: &dyn Fn(&Node) -> bool) -> Vec<&Tree> {
        let mut v = Vec::new();
        self.find_all(pred, &mut v);
        v
    }

    pub fn by_id(&self, id: &str) -> Option<&Tree> {
        self.find(&|n| n.id == id)
    }

    pub fn walk<'a>(&'a self, f: &mut dyn FnMut(&'a Tree, usize), depth: usize) {
        f(self, depth);
        for k in &self.kids {
            k.walk(f, depth + 1);
        }
    }

    /// Human-readable dump for diagnostics (`gcode-probe tree`).
    pub fn dump(&self) -> String {
        let mut out = String::new();
        self.walk(
            &mut |t, d| {
                let n = &t.node;
                let mut line = format!("{}{}", "  ".repeat(d), n.role);
                if !n.subrole.is_empty() {
                    line.push_str(&format!("/{}", n.subrole));
                }
                if !n.id.is_empty() {
                    line.push_str(&format!(" #{}", n.id));
                }
                for (k, v) in [("t", &n.title), ("d", &n.desc), ("v", &n.value), ("h", &n.help)] {
                    if !v.is_empty() {
                        let s: String = v.chars().take(100).collect::<String>().replace('\n', "⏎");
                        line.push_str(&format!(" {k}={s}"));
                    }
                }
                if n.selected {
                    line.push_str(" SELECTED");
                }
                if !n.enabled {
                    line.push_str(" DISABLED");
                }
                out.push_str(&line);
                out.push('\n');
            },
            0,
        );
        out
    }
}

fn cfstr(s: &str) -> CFString {
    CFString::new(s)
}

fn cf_to_string(v: &CFType) -> Option<String> {
    if let Some(s) = v.downcast::<CFString>() {
        return Some(s.to_string());
    }
    if let Some(n) = v.downcast::<CFNumber>() {
        if let Some(i) = n.to_i64() {
            return Some(i.to_string());
        }
        return n.to_f64().map(|f| f.to_string());
    }
    if let Some(b) = v.downcast::<CFBoolean>() {
        return Some(if bool::from(b) { "1".into() } else { "0".into() });
    }
    None
}

fn is_ax_element(r: CFTypeRef) -> bool {
    unsafe { CFGetTypeID(r) == AXUIElementGetTypeID() }
}

fn is_ax_error_value(r: CFTypeRef) -> bool {
    unsafe { CFGetTypeID(r) == AXValueGetTypeID() && AXValueGetType(r as AXValueRef) == kAXValueTypeAXError }
}

pub fn is_trusted() -> bool {
    unsafe { AXIsProcessTrusted() }
}

/// Ask macOS to show the Accessibility permission prompt for this process.
pub fn prompt_trust() -> bool {
    unsafe {
        let key = CFString::wrap_under_get_rule(kAXTrustedCheckOptionPrompt);
        let dict = CFDictionary::from_CFType_pairs(&[(key.as_CFType(), CFBoolean::true_value().as_CFType())]);
        AXIsProcessTrustedWithOptions(dict.as_concrete_TypeRef() as _)
    }
}

impl El {
    pub fn app(pid: i32) -> El {
        let e = unsafe { AXUIElementCreateApplication(pid) };
        unsafe { AXUIElementSetMessagingTimeout(e, 2.0) };
        El(e)
    }

    /// Per-element IPC timeout (seconds). Short timeouts are needed for actions such as
    /// AXShowMenu that block until the menu closes.
    pub fn set_timeout(&self, secs: f32) {
        unsafe { AXUIElementSetMessagingTimeout(self.0, secs) };
    }

    /// Wrap a +0 reference by retaining it.
    unsafe fn retain_from(r: CFTypeRef) -> El {
        CFRetain(r);
        El(r as AXUIElementRef)
    }

    fn copy_attr(&self, name: &str) -> Option<CFType> {
        let n = cfstr(name);
        let mut v: CFTypeRef = ptr::null();
        let err = unsafe { AXUIElementCopyAttributeValue(self.0, n.as_concrete_TypeRef(), &mut v) };
        if err != kAXErrorSuccess || v.is_null() {
            return None;
        }
        Some(unsafe { CFType::wrap_under_create_rule(v) })
    }

    pub fn str_attr(&self, name: &str) -> Option<String> {
        self.copy_attr(name).and_then(|v| cf_to_string(&v))
    }

    pub fn bool_attr(&self, name: &str) -> Option<bool> {
        self.copy_attr(name).and_then(|v| v.downcast::<CFBoolean>().map(bool::from))
    }

    pub fn num_attr(&self, name: &str) -> Option<f64> {
        self.copy_attr(name).and_then(|v| v.downcast::<CFNumber>().and_then(|n| n.to_f64()))
    }

    pub fn el_attr(&self, name: &str) -> Option<El> {
        let v = self.copy_attr(name)?;
        let r = v.as_CFTypeRef();
        if is_ax_element(r) {
            Some(unsafe { El::retain_from(r) })
        } else {
            None
        }
    }

    pub fn els_attr(&self, name: &str) -> Vec<El> {
        let Some(v) = self.copy_attr(name) else { return vec![] };
        els_from_array(&v)
    }

    pub fn children(&self) -> Vec<El> {
        self.els_attr("AXChildren")
    }

    pub fn windows(&self) -> Vec<El> {
        self.els_attr("AXWindows")
    }

    pub fn parent(&self) -> Option<El> {
        self.el_attr("AXParent")
    }

    /// Fetch the common attributes plus children in one call.
    pub fn fetch(&self) -> (Node, Vec<El>) {
        let names: Vec<CFString> = BATCH.iter().map(|s| cfstr(s)).collect();
        let arr = CFArray::from_CFTypes(&names);
        let mut out: CFArrayRef = ptr::null();
        let err = unsafe { AXUIElementCopyMultipleAttributeValues(self.0, arr.as_concrete_TypeRef(), 0, &mut out) };
        let mut node = Node { enabled: true, ..Default::default() };
        let mut kids = Vec::new();
        if err != kAXErrorSuccess || out.is_null() {
            return (node, kids);
        }
        let values: CFArray<CFType> = unsafe { CFArray::wrap_under_create_rule(out) };
        for (i, v) in values.iter().enumerate() {
            let r = v.as_CFTypeRef();
            if r.is_null() || is_ax_error_value(r) {
                continue;
            }
            match BATCH[i] {
                "AXChildren" => kids = els_from_array(&v),
                "AXSelected" => node.selected = v.downcast::<CFBoolean>().map(bool::from).unwrap_or(false),
                "AXEnabled" => node.enabled = v.downcast::<CFBoolean>().map(bool::from).unwrap_or(true),
                name => {
                    let s = cf_to_string(&v).unwrap_or_default();
                    match name {
                        "AXRole" => node.role = s,
                        "AXSubrole" => node.subrole = s,
                        "AXIdentifier" => node.id = s,
                        "AXTitle" => node.title = s,
                        "AXDescription" => node.desc = s,
                        "AXValue" => node.value = s,
                        "AXHelp" => node.help = s,
                        _ => {}
                    }
                }
            }
        }
        (node, kids)
    }

    pub fn node(&self) -> Node {
        self.fetch().0
    }

    /// Snapshot a subtree. `skip` prunes subtrees (their root is kept without children).
    pub fn tree(&self, max_depth: usize, budget: &mut usize, skip: &dyn Fn(&Node) -> bool) -> Tree {
        let (node, kids) = self.fetch();
        *budget = budget.saturating_sub(1);
        let mut t = Tree { node, el: self.clone(), kids: vec![] };
        if max_depth == 0 || *budget == 0 || skip(&t.node) {
            return t;
        }
        for k in kids {
            if *budget == 0 {
                break;
            }
            t.kids.push(k.tree(max_depth - 1, budget, skip));
        }
        t
    }

    pub fn actions(&self) -> Vec<String> {
        let mut arr: CFArrayRef = ptr::null();
        let err = unsafe { AXUIElementCopyActionNames(self.0, &mut arr) };
        if err != kAXErrorSuccess || arr.is_null() {
            return vec![];
        }
        let a: CFArray<CFString> = unsafe { CFArray::wrap_under_create_rule(arr) };
        a.iter().map(|s| s.to_string()).collect()
    }

    pub fn perform(&self, action: &str) -> Result<(), i32> {
        let a = cfstr(action);
        let err = unsafe { AXUIElementPerformAction(self.0, a.as_concrete_TypeRef()) };
        if err == kAXErrorSuccess {
            Ok(())
        } else {
            Err(err)
        }
    }

    pub fn press(&self) -> Result<(), i32> {
        self.perform("AXPress")
    }

    fn set_raw(&self, attr: &str, value: CFTypeRef) -> Result<(), i32> {
        let a = cfstr(attr);
        let err = unsafe { AXUIElementSetAttributeValue(self.0, a.as_concrete_TypeRef(), value as *const c_void) };
        if err == kAXErrorSuccess {
            Ok(())
        } else {
            Err(err)
        }
    }

    pub fn set_str(&self, attr: &str, value: &str) -> Result<(), i32> {
        let v = cfstr(value);
        self.set_raw(attr, v.as_CFTypeRef())
    }

    pub fn set_bool(&self, attr: &str, value: bool) -> Result<(), i32> {
        let v = if value { CFBoolean::true_value() } else { CFBoolean::false_value() };
        self.set_raw(attr, v.as_CFTypeRef())
    }

    pub fn set_num(&self, attr: &str, value: f64) -> Result<(), i32> {
        let v = CFNumber::from(value);
        self.set_raw(attr, v.as_CFTypeRef())
    }
}

fn els_from_array(v: &CFType) -> Vec<El> {
    let Some(untyped) = v.downcast::<CFArray>() else { return vec![] };
    let arr: CFArray<CFType> = unsafe { CFArray::wrap_under_get_rule(untyped.as_concrete_TypeRef()) };
    let mut out = Vec::with_capacity(arr.len() as usize);
    for item in arr.iter() {
        let r = item.as_CFTypeRef();
        if !r.is_null() && is_ax_element(r) {
            out.push(unsafe { El::retain_from(r) });
        }
    }
    out
}
