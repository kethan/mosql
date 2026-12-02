//! `services/acl.js` — policy validation and `can(context, permission)`.
//!
//! A policy is `{ enabled, rules: [{ id, name?, permissions, check? }] }`.
//! Permissions are `role:resource:method` strings; each segment may be `*`.
//! A rule matches when one of its permissions matches the asked one and its
//! optional `check` — a [uqry](crate::matcher) filter — accepts the context.
//!
//! Rules are OR-ed, with one exception: a rule with `"effect": "deny"` refuses
//! the permission no matter what any other rule says. Nothing matching means
//! denied. `enabled: false` grants everything. See [`Acl::decide`] for the
//! decision itself and [`Acl::can`] for the boolean form.
//!
//! Every validation message is the JavaScript `TypeError` text, and lands as
//! [`Error::BadRequest`] (the REST layer maps `TypeError` to 400).

use mosql::Value;

use crate::error::{Error, Result};
use crate::matcher;

/// What a rule does when it matches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Effect {
    /// Grant the permission. The default, and what uflite's own rules do.
    #[default]
    Allow,
    /// Refuse it, whatever the other rules say.
    Deny,
}

/// What [`Acl::decide`] concluded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// An `allow` rule matched and no `deny` rule did.
    Allow,
    /// A `deny` rule matched.
    Deny,
    /// No rule matched; the default is to deny.
    DefaultDeny,
}

impl Decision {
    /// Whether the caller may proceed.
    pub fn is_allowed(self) -> bool {
        matches!(self, Decision::Allow)
    }
}

/// One policy rule. `check` is evaluated with [`matcher::filter`].
#[derive(Debug, Clone, PartialEq)]
pub struct Rule {
    pub id: String,
    pub name: Option<String>,
    pub permissions: Vec<String>,
    /// The row the rule is about, before the change.
    pub check: Option<Value>,
    /// The row the rule allows to become. Judged after the change.
    pub result: Option<Value>,
    /// The fields the rule says something about.
    pub fields: Option<Value>,
    pub effect: Effect,
}

/// Which way a field is being used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// The field is being read.
    Read,
    /// The field is being written.
    Write,
}

/// Who may read or write a field.
///
/// The order is the strictness: `Never` is the strictest and `Everyone`
/// the most open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FieldAccess {
    /// Nobody.
    Never,
    /// The platform's owner.
    Owner,
    /// The owner, or a credential with the admin scope.
    Admin,
    /// Anybody but the owner and an admin.
    User,
    /// Anybody, including a caller with no credential.
    Everyone,
}

impl FieldAccess {
    /// The word a document writes for this access.
    pub fn word(self) -> &'static str {
        match self {
            FieldAccess::Never => "never",
            FieldAccess::Owner => "owner",
            FieldAccess::Admin => "admin",
            FieldAccess::User => "user",
            FieldAccess::Everyone => "everyone",
        }
    }

    /// The access a word stands for.
    pub fn from_word(word: &str) -> Option<FieldAccess> {
        match word {
            "never" => Some(FieldAccess::Never),
            "owner" => Some(FieldAccess::Owner),
            "admin" => Some(FieldAccess::Admin),
            "user" => Some(FieldAccess::User),
            "everyone" => Some(FieldAccess::Everyone),
            _ => None,
        }
    }

    /// Whether a caller in this role may use the field.
    pub fn allows_role(self, role: &str) -> bool {
        match self {
            FieldAccess::Never => false,
            FieldAccess::Owner => role == "owner",
            FieldAccess::Admin => role == "owner" || role == "admin",
            FieldAccess::User => role != "owner" && role != "admin",
            FieldAccess::Everyone => true,
        }
    }
}

/// What the rules say about one field, in one direction.
#[derive(Debug, Clone, PartialEq)]
enum FieldRule {
    /// A word: everybody named by it may use the field.
    Role(FieldAccess),
    /// A check: the field may be used when the check accepts the row.
    Check(Value),
}

/// The rules about one field, gathered from the rules that matched.
#[derive(Debug, Clone, Default)]
struct FieldDecision {
    /// Somebody said `never`.
    never: bool,
    /// The strictest role anybody asked for.
    role: Option<FieldAccess>,
    /// Every check anybody asked for; all of them must accept the row.
    checks: Vec<Value>,
    /// A rule with `effect: deny` said something: its rule is absolute.
    absolute: bool,
}

impl FieldDecision {
    fn add(&mut self, rule: &FieldRule) {
        match rule {
            FieldRule::Role(access) => {
                if *access == FieldAccess::Never {
                    self.never = true;
                }
                self.role = Some(match self.role {
                    Some(current) => current.min(*access),
                    None => *access,
                });
            }
            FieldRule::Check(check) => self.checks.push(check.clone()),
        }
    }

    /// Whether the caller may use the field.
    fn allows(&self, role: &str, context: &Value) -> Result<bool> {
        if self.never {
            return Ok(false);
        }
        if let Some(access) = self.role {
            if !access.allows_role(role) {
                return Ok(false);
            }
        }
        for check in &self.checks {
            if !matcher::filter(check, Some(context))? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// A validated policy.
#[derive(Debug, Clone, PartialEq)]
pub struct Acl {
    enabled: bool,
    rules: Vec<Rule>,
}

/// Every key a rule may have.
///
/// `result` and `fields` are known but not yet enforced by the
/// evaluator: the rule is understood, it just does not do what it says
/// yet. They are still *accepted*, so that a document written against
/// the fuller contract is not refused for being ahead of the platform.
pub const RULE_KEYS: [&str; 7] = [
    "id", "name", "permissions", "check", "result", "fields", "effect",
];

/// `a:b:c` — exactly three non-empty segments.
pub fn is_permission(value: &str) -> bool {    let parts: Vec<&str> = value.split(':').collect();
    parts.len() == 3 && parts.iter().all(|p| !p.is_empty())
}

/// Segment-wise wildcard match: `*` matches any segment. A segment missing
/// from either side (a malformed pattern) never matches, as in JavaScript.
pub fn matches_permission(pattern: &str, permission: &str) -> bool {
    let p: Vec<&str> = pattern.split(':').collect();
    let v: Vec<&str> = permission.split(':').collect();
    let seg = |i: usize| {
        p.get(i)
            .is_some_and(|p| *p == "*" || Some(*p) == v.get(i).copied())
    };
    seg(0) && seg(1) && seg(2)
}

impl Acl {
    /// `createACL(policy)`: validates, or returns the first `TypeError`.
    pub fn new(policy: &Value) -> Result<Acl> {
        let Some(po) = policy.as_object() else {
            return Err(Error::bad_request("Invalid ACL policy"));
        };
        let enabled = match po.get("enabled") {
            Some(Value::Bool(b)) => *b,
            _ => return Err(Error::bad_request("ACL enabled must be a boolean")),
        };
        let Some(Value::Array(rules)) = po.get("rules") else {
            return Err(Error::bad_request("ACL rules must be an array"));
        };
        let mut out = Vec::with_capacity(rules.len());
        for r in rules {
            out.push(validate_rule(r)?);
        }
        Ok(Acl {
            enabled,
            rules: out,
        })
    }

    /// Build directly from typed rules; same validation as [`Acl::new`].
    pub fn from_parts(enabled: bool, rules: Vec<Rule>) -> Result<Acl> {
        let mut o = mosql::Object::new();
        o.set("enabled", Value::Bool(enabled));
        o.set(
            "rules",
            Value::Array(rules.into_iter().map(rule_to_value).collect()),
        );
        Acl::new(&Value::Object(o))
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn rules(&self) -> &[Rule] {
        &self.rules
    }

    /// `can(context, permission)` — the boolean form of [`decide`](Acl::decide).
    pub fn can(&self, context: &Value, permission: &str) -> Result<bool> {
        Ok(self.decide(context, permission)?.is_allowed())
    }

    /// The decision itself, so a caller can tell "denied by a rule" from
    /// "denied because nothing granted it".
    ///
    /// A matching `deny` wins over any number of matching `allow` rules, and it
    /// short-circuits the scan. `Err` only when a rule `check` uses an operator
    /// uqry would throw on.
    pub fn decide(&self, context: &Value, permission: &str) -> Result<Decision> {
        if !self.enabled {
            return Ok(Decision::Allow);
        }
        if !is_permission(permission) {
            return Ok(Decision::DefaultDeny);
        }
        let mut allowed = false;
        for rule in &self.rules {
            if !rule
                .permissions
                .iter()
                .any(|p| matches_permission(p, permission))
            {
                continue;
            }
            let matched = match &rule.check {
                None => true,
                Some(check) => matcher::filter(check, Some(context))?,
            };
            if !matched {
                continue;
            }
            if rule.effect == Effect::Deny {
                return Ok(Decision::Deny);
            }
            allowed = true;
        }
        Ok(if allowed {
            Decision::Allow
        } else {
            Decision::DefaultDeny
        })
    }

    /// The decision for a write.
    ///
    /// A rule's `check` is judged against the row **before** the change
    /// and its `result` against the row **after** it: a rule with a
    /// check but no result says "you may touch these rows", and a rule
    /// with a result says "…and the row may only become this".
    ///
    /// Every matching rule's result must accept the row after the
    /// change. A rule that applies and says the row may only become
    /// something else is a rule the caller has broken, whatever the
    /// other rules allow.
    ///
    /// A read is judged by [`Acl::decide`] and not by this: a `result`
    /// says what a row may *become*, and a row that is not being changed
    /// is not becoming anything.
    pub fn decide_write(
        &self,
        before: &Value,
        after: &Value,
        permission: &str,
    ) -> Result<Decision> {
        if !self.enabled {
            return Ok(Decision::Allow);
        }
        if !is_permission(permission) {
            return Ok(Decision::DefaultDeny);
        }
        let mut allowed = false;
        for rule in &self.rules {
            if !rule
                .permissions
                .iter()
                .any(|p| matches_permission(p, permission))
            {
                continue;
            }
            let matched = match &rule.check {
                None => true,
                Some(check) => matcher::filter(check, Some(before))?,
            };
            if !matched {
                continue;
            }
            if rule.effect == Effect::Deny {
                return Ok(Decision::Deny);
            }
            allowed = true;
            if let Some(result) = &rule.result {
                if !matcher::filter(result, Some(after))? {
                    return Ok(Decision::DefaultDeny);
                }
            }
        }
        Ok(if allowed {
            Decision::Allow
        } else {
            Decision::DefaultDeny
        })
    }

    /// Whether the caller may read or write a field of the row.
    ///
    /// `permission` says who is asking — its first segment is the
    /// caller's role — and `context` is the row the field is in. The
    /// rules that apply to the row are the rules that match the
    /// permission and whose check accepts the row.
    ///
    /// The rules compose: the strictest wins, and every check anybody
    /// asked for must accept the row. A rule with `effect: "deny"` is
    /// absolute — its own field rule decides, whatever any other rule
    /// grants.
    pub fn may_use_field(
        &self,
        context: &Value,
        permission: &str,
        field: &str,
        direction: Direction,
    ) -> Result<bool> {
        if !self.enabled {
            return Ok(true);
        }
        let role = permission.split(':').next().unwrap_or("");
        let mut allowed = FieldDecision::default();
        let mut denied: Option<FieldDecision> = None;
        for rule in &self.rules {
            if !rule
                .permissions
                .iter()
                .any(|p| matches_permission(p, permission))
            {
                continue;
            }
            let matched = match &rule.check {
                None => true,
                Some(check) => matcher::filter(check, Some(context))?,
            };
            if !matched {
                continue;
            }
            let Some(fields) = &rule.fields else { continue };
            let Some(entry) = fields.as_object().and_then(|o| o.get(field)) else {
                continue;
            };
            let Some(field_rule) = field_rule_for(entry, direction) else {
                continue;
            };
            if rule.effect == Effect::Deny {
                let decision = denied.get_or_insert_with(FieldDecision::default);
                decision.absolute = true;
                decision.add(&field_rule);
                continue;
            }
            allowed.add(&field_rule);
        }
        // A deny rule's field rule is absolute: it decides on its own.
        if let Some(decision) = &denied {
            return decision.allows(role, context);
        }
        allowed.allows(role, context)
    }
}

/// The rule about one field, in one direction.
///
/// `None` when the rule says nothing about that direction — a rule
/// with only a `write` says nothing about reading.
fn field_rule_for(entry: &Value, direction: Direction) -> Option<FieldRule> {
    match entry {
        Value::Str(word) => FieldAccess::from_word(word).map(FieldRule::Role),
        Value::Object(o) => {
            let key = match direction {
                Direction::Read => "read",
                Direction::Write => "write",
            };
            match o.get(key)? {
                Value::Str(word) => FieldAccess::from_word(word).map(FieldRule::Role),
                Value::Object(check) => Some(FieldRule::Check(Value::Object(check.clone()))),
                _ => None,
            }
        }
        _ => None,
    }
}

fn validate_rule(rule: &Value) -> Result<Rule> {
    let Some(ro) = rule.as_object() else {
        return Err(Error::bad_request("Invalid ACL rule"));
    };
    // A rule has exactly these keys. A misspelled `check` that is quietly
    // ignored is a rule that quietly allows more than it looks like it
    // allows, so an unknown key is refused rather than dropped.
    //
    // `result` and `fields` are known but not yet enforced: the rule is
    // understood, it just does not do what it says yet. Refusing them
    // would refuse a document that is merely ahead of the platform.
    for key in ro.keys() {
        if !RULE_KEYS.contains(&key) {
            return Err(Error::bad_request(&format!(
                "Unknown ACL rule key: {key}"
            )));
        }
    }
    let id = match ro.get("id") {
        Some(Value::Str(s)) if !s.is_empty() => s.clone(),
        _ => return Err(Error::bad_request("ACL rule id is required")),
    };
    // `rule.name !== undefined && typeof rule.name !== 'string'`: present but
    // not a string (null included) is an error; absent is fine.
    let name = match ro.get("name") {
        None => None,
        Some(Value::Str(s)) => Some(s.clone()),
        Some(_) => return Err(Error::bad_request("ACL rule name must be a string")),
    };
    // JS: `!Array.isArray(rule.permissions) || !rule.permissions.length`
    let permissions = match ro.get("permissions") {
        Some(Value::Array(items)) if !items.is_empty() => items,
        _ => return Err(Error::bad_request("ACL rule permissions are required")),
    };
    let mut perms = Vec::with_capacity(permissions.len());
    for p in permissions {
        match p.as_str() {
            Some(s) if is_permission(s) => perms.push(s.to_string()),
            _ => return Err(Error::bad_request("Invalid ACL permission")),
        }
    }
    let check = match ro.get("check") {
        None => None,
        Some(c) if c.is_object() => Some(c.clone()),
        Some(_) => return Err(Error::bad_request("ACL rule check must be an object")),
    };
    // `result` is the same shape as `check`, and is judged against the
    // row after the change.
    let result = match ro.get("result") {
        None => None,
        Some(c) if c.is_object() => Some(c.clone()),
        Some(_) => return Err(Error::bad_request("ACL rule result must be an object")),
    };
    // `fields` says who may read and who may write each field.
    let fields = match ro.get("fields") {
        None => None,
        Some(f) if f.is_object() => {
            for (name, rule) in f.as_object().expect("an object").iter() {
                validate_field_rule(name, rule)?;
            }
            Some(f.clone())
        }
        Some(_) => return Err(Error::bad_request("ACL rule fields must be an object")),
    };
    // Absent means `allow`, so uflite's own policies mean what they always did.
    let effect = match ro.get("effect") {
        None => Effect::Allow,
        Some(Value::Str(s)) if s == "allow" => Effect::Allow,
        Some(Value::Str(s)) if s == "deny" => Effect::Deny,
        Some(_) => {
            return Err(Error::bad_request(
                "ACL rule effect must be 'allow' or 'deny'",
            ))
        }
    };
    Ok(Rule {
        id,
        name,
        permissions: perms,
        check,
        result,
        fields,
        effect,
    })
}

/// Check one field's rule.
///
/// A field's rule is either a word — everybody, user, admin, owner,
/// never — or an object with `read` and `write`, each of them a word or
/// a check. A rule that says nothing is refused: a field that says
/// nothing about who may read it is a field everybody may read, and
/// that is not what anybody means to write.
fn validate_field_rule(name: &str, rule: &Value) -> Result<()> {
    match rule {
        Value::Str(word) => {
            if FieldAccess::from_word(word).is_none() {
                return Err(Error::bad_request(&format!(
                    "Unknown ACL field role: {word}"
                )));
            }
            Ok(())
        }
        Value::Object(o) => {
            if o.is_empty() {
                return Err(Error::bad_request(&format!(
                    "ACL field {name} says nothing: it needs read or write"
                )));
            }
            for (key, value) in o.iter() {
                match key.as_str() {
                    "read" | "write" => match value {
                        Value::Str(word) => {
                            if FieldAccess::from_word(word).is_none() {
                                return Err(Error::bad_request(&format!(
                                    "Unknown ACL field role: {word}"
                                )));
                            }
                        }
                        Value::Object(_) => {}
                        _ => {
                            return Err(Error::bad_request(&format!(
                                "ACL field {name} {key} must be a role or a check"
                            )))
                        }
                    },
                    other => {
                        return Err(Error::bad_request(&format!(
                            "Unknown ACL field key: {other}"
                        )))
                    }
                }
            }
            Ok(())
        }
        _ => Err(Error::bad_request(&format!(
            "ACL field {name} must be a role or an object"
        ))),
    }
}

impl Rule {
    /// Back to the JSON shape `Acl::new` accepts. `effect` is written only
    /// when it is `deny`, since `allow` is the default.
    pub fn to_value(&self) -> Value {
        let mut o = mosql::Object::new();
        o.set("id", Value::Str(self.id.clone()));
        if let Some(n) = &self.name {
            o.set("name", Value::Str(n.clone()));
        }
        o.set(
            "permissions",
            Value::Array(self.permissions.iter().cloned().map(Value::Str).collect()),
        );
        if let Some(c) = &self.check {
            o.set("check", c.clone());
        }
        if let Some(r) = &self.result {
            o.set("result", r.clone());
        }
        if let Some(f) = &self.fields {
            o.set("fields", f.clone());
        }
        if self.effect == Effect::Deny {
            o.set("effect", Value::str("deny"));
        }
        Value::Object(o)
    }
}

fn rule_to_value(r: Rule) -> Value {
    r.to_value()
}
