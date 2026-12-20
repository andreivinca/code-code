export const exampleTab = "Stations.sql";
export const exampleQuery = `SELECT s.name AS station,
       COUNT(*) AS sessions,
       SUM(o.frames) AS frames
FROM stations AS s
JOIN observations AS o
  ON o.station_id = s.id
GROUP BY s.name
ORDER BY frames DESC;`;
