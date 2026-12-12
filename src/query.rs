//! Explicit pagination and validated query keys. No background pagination occurs.

use std::collections::BTreeSet;

use crate::resources::{validate_wire_key, Target};

pub(crate) const MAX_API_INTEGER: u64 = 9_007_199_254_740_991;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterOperator {
    Equal,
    StartsWith,
    Contains,
    GreaterThan,
    GreaterThanOrEqual,
    LessThan,
    LessThanOrEqual,
}

impl FilterOperator {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Equal => "equal",
            Self::StartsWith => "startsWith",
            Self::Contains => "contains",
            Self::GreaterThan => "greaterThan",
            Self::GreaterThanOrEqual => "greaterThanOrEqual",
            Self::LessThan => "lessThan",
            Self::LessThanOrEqual => "lessThanOrEqual",
        }
    }
}

/// Keys and operator spelling are validated; compatibility with a particular
/// field's value type still requires the caller's current definitions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    key: String,
    operator: FilterOperator,
    value: String,
    negated: bool,
}

impl Filter {
    pub fn new(
        key: impl Into<String>,
        operator: FilterOperator,
        value: impl Into<String>,
    ) -> Result<Self, String> {
        let key = key.into();
        let mut parts = key.split(':');
        validate_wire_key(parts.next().unwrap_or_default())?;
        if let Some(direction) = parts.next() {
            if !matches!(direction, "asSource" | "asDestination") || parts.next().is_some() {
                return Err("query direction must be asSource or asDestination".into());
            }
        }
        Ok(Self {
            key,
            operator,
            value: value.into(),
            negated: false,
        })
    }

    pub fn negated(mut self) -> Self {
        self.negated = true;
        self
    }

    pub fn pair(&self) -> (String, String) {
        let prefix = if self.negated { "-" } else { "" };
        (
            format!("{}[{prefix}{}]", self.key, self.operator.as_str()),
            self.value.clone(),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordStatus {
    Active,
    Trashed,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ListQuery {
    page: MemberQuery,
    filters: Vec<Filter>,
    status: Option<RecordStatus>,
}

impl ListQuery {
    pub fn new(limit: u8, offset: u64) -> Result<Self, String> {
        Ok(Self {
            page: MemberQuery::new(limit, offset)?,
            ..Self::default()
        })
    }

    pub fn with_filter(mut self, filter: Filter) -> Self {
        self.filters.push(filter);
        self
    }
    pub fn with_status(mut self, status: RecordStatus) -> Self {
        self.status = Some(status);
        self
    }
    pub fn limit(&self) -> u8 {
        self.page.limit
    }
    pub fn offset(&self) -> u64 {
        self.page.offset
    }

    pub fn validate_for(&self, target: &Target) -> Result<(), String> {
        self.pairs_for(target).map(|_| ())
    }

    pub(crate) fn pairs_for(&self, target: &Target) -> Result<Vec<(String, String)>, String> {
        if matches!(target, Target::Custom { .. }) && self.status.is_some() {
            return Err("custom-object trash-state filtering is not established".into());
        }
        self.pairs()
    }

    /// Advance by requested page size, not the number of visible records returned.
    pub fn advance(&self, total_count: u64) -> Option<Self> {
        let offset = self.offset().checked_add(u64::from(self.limit()))?;
        if offset >= total_count || offset > MAX_API_INTEGER {
            return None;
        }
        let mut next = self.clone();
        next.page.offset = offset;
        Some(next)
    }

    pub fn pairs(&self) -> Result<Vec<(String, String)>, String> {
        let mut pairs = self.page.pairs()?;
        if let Some(status) = self.status {
            let value = match status {
                RecordStatus::Active => "active",
                RecordStatus::Trashed => "trashed",
            };
            pairs.push(("status".into(), value.into()));
        }
        let mut keys = BTreeSet::new();
        for filter in &self.filters {
            if !keys.insert((&filter.key, filter.operator.as_str(), filter.negated)) {
                return Err("duplicate query filter operator for the same key".into());
            }
            pairs.push(filter.pair());
        }
        Ok(pairs)
    }
}

/// The member endpoint documents pagination only; do not assume record filters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberQuery {
    limit: u8,
    offset: u64,
}

impl Default for MemberQuery {
    fn default() -> Self {
        Self {
            limit: 25,
            offset: 0,
        }
    }
}

impl MemberQuery {
    pub fn new(limit: u8, offset: u64) -> Result<Self, String> {
        if !(1..=25).contains(&limit) || offset > MAX_API_INTEGER {
            return Err("pagination requires limit 1..=25 and offset 0..=9007199254740991".into());
        }
        Ok(Self { limit, offset })
    }
    pub fn pairs(&self) -> Result<Vec<(String, String)>, String> {
        Ok(vec![
            ("limit".into(), self.limit.to_string()),
            ("offset".into(), self.offset.to_string()),
        ])
    }
}
