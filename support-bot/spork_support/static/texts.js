// The texts the scripts show, in the language of the page (<html lang>).

const TEXTS = {
  en: {
    status: {
      working: "Investigating…",
      idle: "",
      limit: "This conversation has reached its limit. If the problem remains, please open an issue at https://github.com/hanshuebner/scsi-spork/issues.",
      refused: "The assistant could not answer this. Try to put it differently.",
      error: "Something went wrong. Send a message to try again, or come back later.",
      ended: "This conversation has ended.",
    },
    activity: {
      looking: "Looking through the project",
      searching: "Searching the manual and the source",
      reading: "Reading",
      checking: "Checking a configuration",
      working: "Working",
    },
    login: "Your login has expired. Log in again in a new tab, then come back here and try again: ",
    logIn: "log in",
    noConnection: "No connection. Please try again.",
    serverAnswered: (status) => `The server answered ${status}.`,
    delete: "Delete",
    deleting: "Deleting…",
    confirmDelete: (title) => `Delete the conversation “${title}” here and at Anthropic?`,
    connectionLost: "Connection lost, trying again…",
    consentFirst: "Please agree first that Anthropic analyses your report. Without that the assistant cannot help.",
    handover: {
      reading: "Reading the logs and the configuration from your board. Keep the board's page open…",
      ready: "Your board's logs and configuration are ready and will be in the form after you log in here, in this tab. They have not been sent anywhere.",
      failed: "This browser could not keep the files of your board. Please add them in the form yourself.",
    },
  },
  de: {
    status: {
      working: "Wird untersucht…",
      idle: "",
      limit: "Diese Unterhaltung hat ihre Grenze erreicht. Wenn das Problem bleibt, eröffne bitte ein Issue unter https://github.com/hanshuebner/scsi-spork/issues.",
      refused: "Darauf konnte der Assistent nicht antworten. Versuch es anders zu formulieren.",
      error: "Etwas ist schiefgegangen. Schick eine Nachricht, um es noch einmal zu versuchen, oder komm später wieder.",
      ended: "Diese Unterhaltung ist beendet.",
    },
    activity: {
      looking: "Sieht sich das Projekt an",
      searching: "Durchsucht Handbuch und Quelltext",
      reading: "Liest",
      checking: "Prüft eine Konfiguration",
      working: "Arbeitet",
    },
    login: "Deine Anmeldung ist abgelaufen. Melde dich in einem neuen Tab wieder an, komm dann hierher zurück und versuch es noch einmal: ",
    logIn: "anmelden",
    noConnection: "Keine Verbindung. Bitte versuch es noch einmal.",
    serverAnswered: (status) => `Der Server hat mit ${status} geantwortet.`,
    delete: "Löschen",
    deleting: "Wird gelöscht…",
    confirmDelete: (title) => `Die Unterhaltung „${title}“ hier und bei Anthropic löschen?`,
    connectionLost: "Verbindung unterbrochen, neuer Versuch…",
    consentFirst: "Bitte willige zuerst ein, dass Anthropic deinen Bericht auswertet. Ohne das kann der Assistent nicht helfen.",
    handover: {
      reading: "Die Logs und die Konfiguration werden von deinem Board gelesen. Lass die Seite des Boards offen…",
      ready: "Die Logs und die Konfiguration deines Boards liegen bereit und stehen nach der Anmeldung hier, in diesem Tab, im Formular. Sie wurden nirgendwohin gesendet.",
      failed: "Dieser Browser konnte die Dateien deines Boards nicht aufbewahren. Bitte füge sie selbst im Formular ein.",
    },
  },
};

export const T = TEXTS[document.documentElement.lang] ?? TEXTS.en;
