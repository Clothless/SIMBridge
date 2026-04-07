use sqlx::PgPool;
use std::time::Duration;
use tokio::sync::mpsc;
use tracing::{Id, Subscriber};
use tracing_subscriber::{layer::Context, Layer, registry::LookupSpan};
use uuid::Uuid;
use serde_json::{json, Value};

#[derive(Debug)]
pub enum TraceCommand {
    SpanStarted {
        span_id: String,
        trace_id: String,
        parent_span_id: Option<String>,
        name: String,
        level: String,
        target: String,
    },
    SpanEnded {
        span_id: String,
        duration_ms: i64,
        status: String,
    },
    SpanRecord {
        span_id: String,
        fields: Value,
    },
    Event {
        span_id: Option<String>,
        trace_id: String,
        level: String,
        target: String,
        message: String,
        fields: Value,
    },
}

pub struct PgTracingLayer {
    sender: mpsc::Sender<TraceCommand>,
}

impl PgTracingLayer {
    pub fn new(sender: mpsc::Sender<TraceCommand>) -> Self {
        Self { sender }
    }
}

pub async fn pg_trace_writer_task(pool: PgPool, mut receiver: mpsc::Receiver<TraceCommand>, batch_size: usize, flush_interval: Duration) {
    let mut batch = Vec::with_capacity(batch_size);
    let mut interval = tokio::time::interval(flush_interval);

    loop {
        tokio::select! {
            cmd = receiver.recv() => {
                match cmd {
                    Some(cmd) => {
                        batch.push(cmd);
                        if batch.len() >= batch_size {
                            flush_batch(&pool, &mut batch).await;
                        }
                    }
                    None => break, // Channel closed
                }
            }
            _ = interval.tick() => {
                if !batch.is_empty() {
                    flush_batch(&pool, &mut batch).await;
                }
            }
        }
    }
    // Flush remaining
    if !batch.is_empty() {
        flush_batch(&pool, &mut batch).await;
    }
}

async fn flush_batch(pool: &PgPool, batch: &mut Vec<TraceCommand>) {
    // Basic unoptimized individual insert layer. Could be optimized with UNNEST.
    for cmd in batch.drain(..) {
        let res = match cmd {
            TraceCommand::SpanStarted { span_id, trace_id, parent_span_id, name, level, target } => {
                sqlx::query!(
                    r#"
                    INSERT INTO trace_spans (span_id, trace_id, parent_span_id, name, level, target, status)
                    VALUES ($1, $2, $3, $4, $5, $6, 'Started')
                    ON CONFLICT (span_id) DO NOTHING
                    "#,
                    span_id, trace_id, parent_span_id, name, level, target
                ).execute(pool).await
            }
            TraceCommand::SpanEnded { span_id, duration_ms, status } => {
                sqlx::query!(
                    r#"
                    UPDATE trace_spans
                    SET ended_at = NOW(), duration_ms = $1, status = $2
                    WHERE span_id = $3 AND ended_at IS NULL
                    "#,
                    duration_ms, status, span_id
                ).execute(pool).await
            }
            TraceCommand::Event { span_id, trace_id, level, target, message, fields } => {
                sqlx::query!(
                    r#"
                    INSERT INTO trace_events (span_id, trace_id, level, target, message, fields)
                    VALUES ($1, $2, $3, $4, $5, $6)
                    "#,
                    span_id, trace_id, level, target, message, fields as _
                ).execute(pool).await
            }
            TraceCommand::SpanRecord { .. } => {
                // This would build an update query dynamically or we handle specific fields
                // simplified for now.
                Ok(Default::default())
            }
        };

        if let Err(e) = res {
            eprintln!("Failed to flush trace: {:?}", e);
        }
    }
}

pub struct CustomVisitor {
    fields: serde_json::Map<String, Value>,
    message: String,
}
impl CustomVisitor {
    pub fn new() -> Self {
        Self { fields: serde_json::Map::new(), message: String::new() }
    }
}
impl tracing::field::Visit for CustomVisitor {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.message = format!("{:?}", value);
        } else {
            self.fields.insert(field.name().to_string(), json!(format!("{:?}", value)));
        }
    }
    fn record_i64(&mut self, field: &tracing::field::Field, value: i64) {
        self.fields.insert(field.name().to_string(), json!(value));
    }
    fn record_f64(&mut self, field: &tracing::field::Field, value: f64) {
        self.fields.insert(field.name().to_string(), json!(value));
    }
    fn record_bool(&mut self, field: &tracing::field::Field, value: bool) {
        self.fields.insert(field.name().to_string(), json!(value));
    }
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if field.name() == "message" {
            self.message = value.to_string();
        } else {
            self.fields.insert(field.name().to_string(), json!(value));
        }
    }
}

impl<S> Layer<S> for PgTracingLayer
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_new_span(&self, attrs: &tracing::span::Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        if let Some(span) = ctx.span(id) {
            let span_id = format!("{}", id.into_u64());
            let name = span.name().to_string();
            let level = attrs.metadata().level().to_string();
            let target = attrs.metadata().target().to_string();
            
            let parent_span_id = span.parent().map(|p| format!("{}", p.id().into_u64()));
            
            // Generate a trace_id (could use OpenTelemetry or just a UUID)
            let trace_id = Uuid::new_v4().to_string(); // In a real app propagate this better.
            
            let _ = self.sender.try_send(TraceCommand::SpanStarted {
                span_id,
                trace_id,
                parent_span_id,
                name,
                level,
                target,
            });
        }
    }

    fn on_event(&self, event: &tracing::Event<'_>, ctx: Context<'_, S>) {
        let mut visitor = CustomVisitor::new();
        event.record(&mut visitor);
        
        let span_id = ctx.event_span(event).map(|s| format!("{}", s.id().into_u64()));
        let trace_id = Uuid::new_v4().to_string(); // Needs propagation.
        
        let level = event.metadata().level().to_string();
        let target = event.metadata().target().to_string();

        let _ = self.sender.try_send(TraceCommand::Event {
            span_id,
            trace_id,
            level,
            target,
            message: visitor.message,
            fields: Value::Object(visitor.fields),
        });
    }

    fn on_record(&self, id: &Id, values: &tracing::span::Record<'_>, _ctx: Context<'_, S>) {
        let mut visitor = CustomVisitor::new();
        values.record(&mut visitor);
        let span_id = format!("{}", id.into_u64());
        
        if !visitor.fields.is_empty() {
            let _ = self.sender.try_send(TraceCommand::SpanRecord {
                span_id,
                fields: Value::Object(visitor.fields),
            });
        }
    }

    fn on_close(&self, id: Id, _ctx: Context<'_, S>) {
        let span_id = format!("{}", id.into_u64());
        let _ = self.sender.try_send(TraceCommand::SpanEnded {
            span_id,
            duration_ms: 0, // In practice, track start time to measure duration_ms
            status: "Ok".to_string(), // In practice, handle errors
        });
    }
}
