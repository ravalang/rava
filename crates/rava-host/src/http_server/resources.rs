//! Reply ownership through the shared task-local resource table.
use super::{Accepted, Reply, Request, Response, ServerIssue};
use crate::{
    EffectiveWait, Grant, Host, Kind,
    extensions::{CloseFailure, ResourceDriver, ResourceRef, Settlement, TaskId},
    files,
    transport::Cancellation,
};
use std::time::{Duration, Instant};

// The request's allocation is already reserved; the carrier is moved on the stack.
#[allow(clippy::large_enum_variant)]
pub enum Received {
    Arrived {
        request: Request,
        reply: ResourceRef,
    },
    Idle,
    Stopped,
}

struct ReplyDriver(Option<Reply>);
impl ResourceDriver for ReplyDriver {
    fn close(&mut self) -> Result<Settlement, CloseFailure> {
        self.0.take();
        Ok(Settlement {
            commitment: crate::extensions::Commitment::NotCommitted,
            detail: "reply discarded".into(),
        })
    }
    fn cancel(&mut self) {
        self.0.take();
    }
    fn release(&mut self) {
        self.0.take();
    }
    fn revoke(&mut self) {
        self.0.take();
    }
    fn http_reply(&mut self) -> Option<&mut Option<Reply>> {
        Some(&mut self.0)
    }
}

impl Host {
    pub fn http_accept(
        &self,
        grant: Grant,
        wait: EffectiveWait,
        cancellation: &Cancellation,
        task: TaskId,
        budget: &mut files::Budget<'_>,
    ) -> Result<Received, ServerIssue> {
        let entry = self
            .entry(grant, Kind::HttpServer)
            .map_err(|_| ServerIssue::Denied)?;
        let table_grant = {
            let mut cached = entry
                .file_resource_grant
                .lock()
                .map_err(|_| ServerIssue::Unavailable)?;
            if let Some(token) = *cached {
                token
            } else {
                let flags = self
                    .file_active(grant, Kind::HttpServer)
                    .map_err(|_| ServerIssue::Denied)?;
                let mut table = self.table().map_err(|_| ServerIssue::Unavailable)?;
                let token = table
                    .issue_grant(Kind::HttpServer.source())
                    .map_err(|_| ServerIssue::Denied)?;
                table
                    .bind_active(token, flags)
                    .map_err(|_| ServerIssue::Denied)?;
                *cached = Some(token);
                token
            }
        };
        let reservation = self
            .table()
            .map_err(|_| ServerIssue::Unavailable)?
            .reserve_resource(table_grant, "Rava.HttpServer.Reply", task, budget)
            .map_err(|_| ServerIssue::Busy)?;
        let server = self.http_server(grant, false)?;
        loop {
            if cancellation.is_cancelled() {
                return Err(ServerIssue::Cancelled);
            }
            self.entry(grant, Kind::HttpServer)
                .map_err(|_| ServerIssue::Denied)?;
            let slice = match wait {
                EffectiveWait::Immediate => Duration::ZERO,
                EffectiveWait::Until(at) => at
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(20)),
                EffectiveWait::Unbounded => Duration::from_millis(20),
            };
            match server.accept(slice)? {
                Accepted::Idle => {
                    if matches!(wait, EffectiveWait::Immediate)
                        || matches!(wait,EffectiveWait::Until(at) if Instant::now()>=at)
                    {
                        return Ok(Received::Idle);
                    }
                }
                Accepted::Stopped => return Ok(Received::Stopped),
                Accepted::Arrived(arrived) => {
                    let mut driver: Option<Box<dyn ResourceDriver>> =
                        Some(Box::new(ReplyDriver(Some(arrived.reply))));
                    let reply = self
                        .table()
                        .map_err(|_| ServerIssue::Unavailable)?
                        .publish_reserved(reservation, task, 0, &mut driver)
                        .map_err(|_| ServerIssue::Denied)?;
                    return Ok(Received::Arrived {
                        request: arrived.request,
                        reply,
                    });
                }
            }
        }
    }

    pub fn http_respond(
        &self,
        token: ResourceRef,
        response: Option<Response>,
        task: TaskId,
    ) -> Result<(), ServerIssue> {
        if token.kind() != "Rava.HttpServer.Reply" {
            return Err(ServerIssue::Denied);
        }
        let reply = {
            let mut table = self.table().map_err(|_| ServerIssue::Unavailable)?;
            let mut used = table
                .begin_settlement(token, task)
                .map_err(|_| ServerIssue::Denied)?;
            let reply = used.driver.http_reply().and_then(Option::take);
            table.end_settlement(used);
            reply
        }
        .ok_or(ServerIssue::Cancelled)?;
        if let Some(response) = response {
            reply.respond(response)
        } else {
            drop(reply);
            Ok(())
        }
    }
}
