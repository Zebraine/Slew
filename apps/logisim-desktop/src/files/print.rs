use super::{Dialog, Files, Response};
use logisim_editor::{Language, i18n::tr, tf};
use std::{path::Path, process::Command};

mod job;
use job::Delivery;
pub(super) use job::{Job, Report};
impl Files {
    pub(super) fn respond_to_print(
        &mut self,
        dialog: Dialog,
        response: Response,
        language: Language,
    ) {
        match (dialog, response) {
            (dialog, Response::Wait) => self.dialog = Some(dialog),
            (Dialog::PrintPreview(_), Response::Cancel) => {}
            (Dialog::PrintPreview(preview), Response::Print) => {
                match Job::start(preview.png, language) {
                    Ok(job) => self.dialog = Some(Dialog::Printing(job)),
                    Err(error) => self.print_result(Err(error.to_string()).into()),
                }
            }
            (Dialog::Printing(job), Response::Cancel) => {
                job.cancel();
                self.dialog = Some(Dialog::Printing(job));
            }
            (Dialog::Printing(job), Response::Printed) => self.print_result(job.finish()),
            _ => unreachable!("unrelated print dialog response"),
        }
    }

    pub(super) fn print_result(&mut self, report: Report) {
        let (title, mut body) = match report.status {
            Ok(Delivery::Sent) => ("Print", tr("Sent to the default printer.").to_owned()),
            Ok(Delivery::Cancelled) => ("Print", tr("Print cancelled.").to_owned()),
            Err(error) => ("Print failed", error),
        };
        if let Some(warning) = report.cleanup_warning {
            body.push('\n');
            body.push_str(&tf!(
                "Could not clean up temporary print files: {}",
                warning
            ));
        }
        self.dialog = Some(Dialog::ImageMessage { title, body });
    }
}

fn printer_command(path: &Path, windows: bool) -> Command {
    if windows {
        let mut command = Command::new("powershell.exe");
        // Pass the path as data. -Wait keeps the PNG alive while its print handler reads it.
        command.env("LOGISIM_PRINT_FILE", path).args(["-NoProfile", "-NonInteractive", "-Command",
            "$ErrorActionPreference = 'Stop'; $p = Start-Process -FilePath $env:LOGISIM_PRINT_FILE -Verb Print -Wait -PassThru; exit $p.ExitCode"]);
        command
    } else {
        let mut command = Command::new("lp");
        command.arg(path);
        command
    }
}

#[cfg(test)]
mod tests;
