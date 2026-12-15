//! Policy rule, question and approval store facades on `Core`.

use orbyn_contracts::{
    Approval, ApprovalState, CreatePolicyRule, PolicyRule, QuestionRequest, QuestionState,
};

use crate::Core;
use crate::error::Result;

impl Core {
    pub fn list_policy_rules(&self) -> Result<Vec<PolicyRule>> {
        self.store.list_rules()
    }

    pub fn add_policy_rule(&self, rule: &CreatePolicyRule, actor: &str) -> Result<PolicyRule> {
        self.store.add_rule(rule, actor)
    }

    pub fn delete_policy_rule(&self, id: &str, actor: &str) -> Result<()> {
        self.store.delete_rule(id, actor)
    }

    pub fn list_questions(
        &self,
        thread_id: Option<&str>,
        state: Option<QuestionState>,
    ) -> Result<Vec<QuestionRequest>> {
        self.store.list_questions(thread_id, state)
    }

    pub fn list_approvals(&self, state: Option<ApprovalState>) -> Result<Vec<Approval>> {
        self.store.list_approvals(state)
    }

    pub fn pending_approvals_for_thread(&self, thread_id: &str) -> Result<Vec<Approval>> {
        self.store.pending_for_thread(thread_id)
    }

    pub fn approval(&self, id: &str) -> Result<Approval> {
        self.store.approval(id)
    }

    pub fn approval_position(&self, id: &str) -> Result<(String, i64)> {
        self.store.approval_position(id)
    }
}
