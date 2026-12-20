import { createRoot } from "react-dom/client";
import "@fontsource/inter/latin-400.css";
import "@fontsource/inter/latin-ext-400.css";
import "@fontsource/jetbrains-mono/latin-400.css";
import "./style.css";

import { Demo } from "./Demo";
createRoot(document.getElementById("root")!).render(<Demo />);
