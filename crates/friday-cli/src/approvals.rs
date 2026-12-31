//! `approvals`, `approve` and `decline`, for requests from any client. Approvals only exist
//! while a turn waits in the daemon.

use anyhow::Result;
use friday_protocol::{ClientMessage, DaemonMessage};

use crate::link::{Link, Place, SOURCE, expect_ok, unexpected};
use crate::render::{dim, local_time, short};

pub async fn list(place: &Place) -> Result<()> {
    match Link::running(place)
        .await?
        .request(ClientMessage::ListApprovals)
        .await?
    {
        DaemonMessage::Approvals { items } => {
            if items.is_empty() {
                println!("Nothing is waiting for you.");
            }
            for approval in &items {
                println!("{}  `{}` with {}", short(&approval.id), approval.tool, approval.input);
                if let Some(reason) = &approval.reason {
                    println!("          {reason}");
                }
                let from = format!(
                    "          asked {} in conversation {}",
                    local_time(&approval.requested_at),
                    short(&approval.conversation)
                );
                println!("{}", dim(&from));
            }
            Ok(())
        }
        other => unexpected(other),
    }
}

pub async fn answer(place: &Place, approval: String, approve: bool) -> Result<()> {
    let answer = ClientMessage::AnswerApproval {
        approval,
        approve,
        source: SOURCE.into(),
    };
    expect_ok(&mut Link::running(place).await?, answer).await?;
    println!("{}", if approve { "Approved." } else { "Declined." });
    Ok(())
}
