CREATE TABLE stations (
  id integer PRIMARY KEY,
  name text NOT NULL,
  elevation_m integer NOT NULL
);
INSERT INTO stations VALUES
  (1, 'Atacama', 2635),
  (2, 'La Palma', 2396),
  (3, 'Mauna Kea', 4205);

CREATE TABLE targets (
  id integer PRIMARY KEY,
  name text NOT NULL,
  magnitude numeric(4, 2) NOT NULL
);
INSERT INTO targets VALUES
  (1, 'Sirius', -1.46),
  (2, 'Canopus', -0.74),
  (3, 'Arcturus', -0.05),
  (4, 'Vega', 0.03),
  (5, 'Rigel', 0.13);

CREATE TABLE observations (
  id integer PRIMARY KEY,
  station_id integer REFERENCES stations,
  target_id integer REFERENCES targets,
  observed_at date NOT NULL,
  frames integer NOT NULL
);
INSERT INTO observations VALUES
  (1, 2, 4, '2026-03-10', 42),
  (2, 1, 2, '2026-03-11', 23),
  (3, 3, 5, '2026-03-12', 36),
  (4, 2, 1, '2026-03-12', 24),
  (5, 1, 1, '2026-03-13', 39),
  (6, 2, 3, '2026-03-14', 18);

CREATE VIEW night_log AS
SELECT o.observed_at, s.name AS station, t.name AS target, o.frames
FROM observations AS o
JOIN stations AS s ON s.id = o.station_id
JOIN targets AS t ON t.id = o.target_id;
