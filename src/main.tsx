import React from "react";
import ReactDOM from "react-dom/client";
// Bundled, not fetched: GeoPoint promises to work with no connection, so the
// typefaces ship inside the app rather than from a font CDN.
import "@fontsource/barlow/400.css";
import "@fontsource/barlow/500.css";
import "@fontsource/barlow/600.css";
import "@fontsource/ibm-plex-mono/400.css";
import "@fontsource/ibm-plex-mono/500.css";
import App from "./App";
import "./styles.css";

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>,
);
