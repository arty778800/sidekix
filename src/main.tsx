import React from "react";
import ReactDOM from "react-dom/client";
import { getCurrentWindow } from "@tauri-apps/api/window";
import App from "./App";
import { SnipView } from "./SnipView";
import { TipView } from "./TipView";
import { OfferView } from "./OfferView";
import { PickView } from "./PickView";
import { MeldView } from "./MeldView";
import { BuddyStage } from "./BuddyStage";
import { BuddyChat } from "./BuddyChat";
import "./frameCap";
import "./styles.css";

// Tailwind's `dark:` classes follow this, so the glass is dark whatever Windows is set to.
document.documentElement.classList.add("dark");

const label = getCurrentWindow().label;

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    {label === "snip" ? <SnipView /> : label === "tip" ? <TipView /> : label === "offer" ? <OfferView /> : label === "pick" ? <PickView /> : label === "meld" ? <MeldView /> : label.startsWith("buddychat-") ? <BuddyChat /> : label.startsWith("buddy-") ? <BuddyStage /> : <App />}
  </React.StrictMode>,
);
