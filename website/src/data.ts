import { exampleQuery, exampleTab } from "./sql/example";

export const remoteMachines = ["dev@observatory", "ops@relay"] as const;
export type RemoteMachine = (typeof remoteMachines)[number];
export type MachineName = "local" | RemoteMachine;

export function homeDirectory(machine: string) {
  return machine === "local" ? "/home/demo" : "/home/" + machine.split("@")[0];
}

type Project = {
  machine: MachineName;
  kind: "dotnet" | "go" | "rust" | "folder" | "sql";
  label: string;
  entry: string;
  files: Record<string, string>;
  chats: Record<string, [string, string]>;
  commands: Record<string, string>;
};
export const apiProject = "Orbit.dotNet.Api";
export const sqlProject = "Orbit SQL";
export const initialProject = "starlight";
export const featuredThread = "Rank the brightest stars";
export const catalog: Record<string, Project> = {
  [apiProject]: {
    machine: "local",
    kind: "dotnet",
    label: ".NET",
    entry: "Program.cs",
    files: {
      "Models/Station.cs": "public record Station(string Name, int Elevation);",
      "Properties/launchSettings.json":
        '{"profiles":{"Orbit":{"commandName":"Project","applicationUrl":"http://localhost:5050"}}}',
      "Program.cs": `var builder = WebApplication.CreateBuilder(args);
var app = builder.Build();

var stations = new Station[] {
    new("Atacama", 2635),
    new("La Palma", 2396),
    new("Mauna Kea", 4205)
};

app.MapGet("/stations", () => {
    var count = stations.Length;
    Console.WriteLine($"Found {count}");
    return Results.Ok(stations);
});
app.MapGet("/health", () => Results.Ok());

app.Run();`,
      "Orbit.dotNet.Api.csproj": `<Project Sdk="Microsoft.NET.Sdk.Web">
  <PropertyGroup>
    <TargetFramework>net10.0</TargetFramework>
    <ImplicitUsings>enable</ImplicitUsings>
  </PropertyGroup>
</Project>`,
      "appsettings.json": '{\n  "AllowedHosts": "*"\n}',
      "Orbit.http":
        "GET http://localhost:5050/stations\n\n###\nGET http://localhost:5050/health",
      "README.md":
        "# Orbit API\n\nRun dotnet run and open Orbit.http to try the endpoints.",
    },
    chats: {
      "List observing stations": [
        "Add an endpoint for our observatories.",
        "GET /stations returns each station’s name and elevation in meters. Try the request in Orbit.http.",
      ],
      "Add a health check": [
        "How can the dashboard check the API?",
        "I added GET /health in Program.cs. It returns HTTP 200 when the API is ready.",
      ],
    },
    commands: {
      "dotnet run": "Listening on http://localhost:5050",
      "dotnet build": "Build succeeded. 0 warnings, 0 errors.",
    },
  },
  [sqlProject]: {
    machine: "local",
    kind: "sql",
    label: "PostgreSQL",
    entry: exampleTab,
    files: { [exampleTab]: exampleQuery },
    chats: {
      "Compare station activity": [
        "Which observatory captured the most frames?",
        "La Palma leads with 84 frames. I joined observations to stations and summed the frames for each site. Try changing DESC to ASC and press Ctrl+Enter to see the quietest site first.",
      ],
    },
    commands: {},
  },
  "sky-relay": {
    machine: "ops@relay",
    kind: "go",
    label: "Go",
    entry: "main.go",
    files: {
      "internal/relay/relay.go": `package relay

import "fmt"

func Format(station string, count int) string {
    return fmt.Sprintf("%s · %d frames", station, count)
}`,
      "internal/relay/relay_test.go": `package relay

import "testing"

func TestFormat(t *testing.T) {
    if Format("La Palma", 42) != "La Palma · 42 frames" {
        t.Error("unexpected frame count")
    }
}`,
      "fixtures/frames.json": '{"station":"La Palma","frames":42}',
      "go.mod": "module sky-relay\n\ngo 1.24",
      "main.go": `package main

import (
    "fmt"
    "sky-relay/internal/relay"
)

func main() {
    station := "La Palma"
    frames := 42

    fmt.Println(relay.Format(station, frames))
}`,
      "README.md":
        "# Sky Relay\n\nSummarize incoming telescope frames.\n\ngo run .\ngo test ./...",
    },
    chats: {
      "Summarize incoming frames": [
        "Show a compact summary for each station.",
        "The relay now prints the station and frame count on one line. Run go run . to see the La Palma sample.",
      ],
      "Test the relay": [
        "Cover the new output format.",
        "TestFormat checks the station name, separator and frame count. Run go test ./... to try it.",
      ],
    },
    commands: {
      "go run .": "La Palma · 42 frames",
      "go test ./...": "ok   sky-relay/internal/relay   0.003s",
    },
  },
  "Field Notes": {
    machine: "local",
    kind: "folder",
    label: "Folder",
    entry: "Checklist.md",
    files: {
      "Observations/Perseids.md":
        "# Perseids\n\nLocation: La Palma\nSky: clear\n\n23:45 — First bright trail above the ridge.",
      "Observations/Orion.md":
        "# Orion\n\nCompare the colors of Betelgeuse and Rigel.",
      "Templates/Session.md":
        "# Observation log\n\nDate:\nLocation:\nConditions:\nEquipment:\n\n## Notes",
      "Checklist.md": `# Night session

## Before sunset
- [x] Charge batteries
- [x] Pack red flashlight
- [ ] Align the mount

## After dark
- [ ] Focus on Vega
- [ ] Capture 42 frames
- [ ] Back up the session`,
      "Locations.csv":
        "Station,Elevation (m)\nAtacama,2635\nLa Palma,2396\nMauna Kea,4205",
      "README.md":
        "# Field Notes\n\nCopy Templates/Session.md into Observations for each night in the field.",
    },
    chats: {
      "Plan a night session": [
        "What should we pack for tonight?",
        "I added a checklist for power, lighting and alignment. After sunset, focus on Vega and take a short test exposure.",
      ],
      "Create a log template": [
        "Make a reusable observation log.",
        "Templates/Session.md includes space for the date, site, conditions, equipment and notes.",
      ],
    },
    commands: {},
  },
  starlight: {
    machine: "dev@observatory",
    kind: "rust",
    label: "Rust",
    entry: "src/lib.rs",
    files: {
      ".github/workflows/test.yml":
        "name: Tests\non: push\njobs:\n  test:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/checkout@v4\n      - run: cargo test",
      "data/stars.csv":
        "name,magnitude\nVega,0.03\nSirius,-1.46\nCanopus,-0.74\nRigel,0.13\nArcturus,-0.05",
      "docs/catalog.md":
        "# Star catalog\n\nApparent magnitude measures brightness as seen from Earth. Smaller values mean brighter stars.",
      "src/lib.rs": `//! Find the brightest stars.

pub struct Star {
    pub name: String,
    pub magnitude: f32,
}

pub fn brightest(
    stars: &mut [Star],
    limit: usize,
) -> &[Star] {
    stars.sort_by(|a, b| {
        a.magnitude
            .total_cmp(&b.magnitude)
    });

    let end = limit.min(stars.len());
    &stars[..end]
}`,
      "src/main.rs": `use starlight::{Star, brightest};

fn main() {
    let csv = include_str!("../data/stars.csv");
    let mut stars: Vec<Star> = csv.lines()
        .skip(1)
        .filter_map(|line| {
            let (name, value) = line.split_once(',')?;
            Some(Star {
                name: name.to_string(),
                magnitude: value.parse().ok()?,
            })
        })
        .collect();

    for star in brightest(&mut stars, 3) {
        println!("{}  {:.2}", star.name, star.magnitude);
    }
}`,
      "tests/ranking.rs": `use starlight::{Star, brightest};

#[test]
fn empty_catalog() {
    assert!(brightest(&mut [], 3).is_empty());
}

#[test]
fn negative_magnitudes_first() {
    let mut stars = [
        Star { name: "Vega".into(), magnitude: 0.03 },
        Star { name: "Sirius".into(), magnitude: -1.46 },
    ];
    let top = brightest(&mut stars, 3);
    assert_eq!(top.len(), 2);
    assert_eq!(top[0].name, "Sirius");
}`,
      ".gitignore": "/target",
      "Cargo.lock":
        'version = 4\n\n[[package]]\nname = "starlight"\nversion = "1.0.0"',
      "Cargo.toml":
        '[package]\nname = "starlight"\nversion = "1.0.0"\nedition = "2024"',
      "README.md":
        "# Starlight\n\nFind the brightest stars in a local catalog.\n\n## Getting started\n\ncargo run\ncargo test",
    },
    chats: {
      [featuredThread]: [
        "Show the three brightest stars in our catalog. Handle small catalogs too.",
        "The brightest stars have the lowest apparent magnitudes.",
      ],
      "Import the star catalog": [
        "Can we use the CSV directly?",
        "The CLI embeds data/stars.csv at build time. It skips the header and ignores rows with invalid magnitudes.",
      ],
      "Test an empty catalog": [
        "What if the catalog is empty?",
        "The ranking function returns an empty slice. I added a regression test in tests/ranking.rs.",
      ],
    },
    commands: {
      "cargo run": "Sirius  -1.46\nCanopus  -0.74\nArcturus  -0.05",
      "cargo test": "test result: ok. 2 passed.",
    },
  },
};
export function projectsOn(machine: MachineName) {
  return Object.keys(catalog).filter(
    (name) => catalog[name].machine === machine,
  );
}
export const projects = Object.fromEntries(
  Object.entries(catalog).map(([name, p]) => [name, p.files]),
);
export const basename = (path: string) => path.split("/").pop()!;
export function workspace(name: string) {
  const { entry, chats, files } = catalog[name];
  return {
    files: { ...files },
    tabs: [entry],
    active: entry,
    folders: ["", ...(entry.includes("/") ? ["src/"] : [])],
    thread: Object.keys(chats)[0],
    branch: "main",
    terminals: [""],
    terminal: 0,
    debugLine: name === apiProject ? 12 : 0,
    showDebug: name === apiProject,
    watches: ["stations.Length", "stations[1].Name"],
  };
}
export type Workspace = ReturnType<typeof workspace>;
