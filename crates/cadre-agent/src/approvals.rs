//! A person's decision on a held tool call. Approved calls run here, with the
//! original agent's context, and the result goes into the task's handoff note
//! for the next session.

use anyhow::Result;
use cadre_gateway::{AgentCtx, ToolCx};
use uuid::Uuid;

use crate::Deps;

pub async fn decide(deps: &Deps, approval_id: Uuid, approve: bool, by: &str) -> Result<String> {
    let a = deps.store.decide_approval(approval_id, approve, by).await?;
    let result = if approve {
        let task = deps.store.get_task(a.task_id).await?;
        let project = deps.store.get_project(a.project_id).await?;
        let agent = deps.store.get_agent(a.agent_id).await?;
        let role = deps
            .roles
            .get(&agent.role)
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("unknown role {}", agent.role))?;
        let workspace = if role.uses_sandbox {
            Some(
                deps.workspaces
                    .prepare(&deps.store, &project, &task)
                    .await?,
            )
        } else {
            None
        };
        let ctx = AgentCtx {
            agent_id: a.agent_id,
            role,
            project,
            task,
        };
        let cx = ToolCx {
            store: &deps.store,
            agent: &ctx,
            workspace: workspace.as_deref(),
            sandbox: None,
            config: &deps.tool_config,
        };
        deps.tools.execute_approved(&cx, &a).await
    } else {
        "rejected".to_string()
    };
    deps.store.finish_approval(approval_id, &result).await?;
    Ok(result)
}
