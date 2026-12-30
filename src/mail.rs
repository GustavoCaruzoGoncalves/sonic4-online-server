//! Outgoing e-mail. Sending happens in the background: neither the wait nor a failure may tell
//! the caller whether an address has an account.

use crate::config::MailConfig;
use lettre::message::Mailbox;
use lettre::{AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor};
use std::path::PathBuf;

/// At the end of every message: the project is not official.
const NOTICE: &str =
    "Sonic the Hedgehog, its characters, names and trademarks are the property of SEGA. This \
    is an unofficial fan project, not affiliated with, authorized, sponsored or endorsed by \
    SEGA. Its maintainer neither owns nor claims any rights to Sonic.\n\n\
    Sonic the Hedgehog, seus personagens, nomes e marcas são propriedade da SEGA. Projeto de \
    fãs não oficial, sem afiliação, autorização, patrocínio ou aprovação da SEGA. O \
    responsável não tem nem reivindica direitos sobre Sonic.";

#[derive(Clone)]
#[allow(clippy::large_enum_variant)] // one per process
pub enum Mailer {
    Smtp {
        transport: AsyncSmtpTransport<Tokio1Executor>,
        from: Mailbox,
    },
    Directory(PathBuf),
}

impl Mailer {
    pub fn new(config: &MailConfig) -> Result<Self, String> {
        Ok(match config {
            MailConfig::Directory(dir) => {
                std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
                Self::Directory(dir.clone())
            }
            MailConfig::Smtp { url, from } => Self::Smtp {
                transport: AsyncSmtpTransport::<Tokio1Executor>::from_url(url)
                    .map_err(|e| format!("SMTP_URL: {e}"))?
                    .build(),
                from: from.parse().map_err(|e| format!("MAIL_FROM: {e}"))?,
            },
        })
    }

    pub fn send(&self, to: &str, subject: &'static str, body: String) {
        let (mailer, to) = (self.clone(), to.to_string());
        tokio::spawn(async move {
            if let Err(error) = mailer.deliver(&to, subject, body).await {
                tracing::error!(error, subject, "e-mail not sent");
            }
        });
    }

    async fn deliver(&self, to: &str, subject: &str, body: String) -> Result<(), String> {
        let body = format!("{body}\n\n-- \nSonic 4 Recompiled\n\n{NOTICE}\n");
        match self {
            Self::Directory(dir) => {
                let name = format!(
                    "{}-{}.txt",
                    chrono::Utc::now().format("%Y%m%dT%H%M%S%.6f"),
                    uuid::Uuid::new_v4()
                );
                let text = format!("To: {to}\nSubject: {subject}\n\n{body}");
                tokio::fs::write(dir.join(name), text)
                    .await
                    .map_err(|e| e.to_string())
            }
            Self::Smtp { transport, from } => {
                let message = Message::builder()
                    .from(from.clone())
                    .to(to.parse().map_err(|_| "invalid recipient".to_string())?)
                    .subject(subject)
                    .body(body)
                    .map_err(|e| e.to_string())?;
                transport
                    .send(message)
                    .await
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            }
        }
    }
}
