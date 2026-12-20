export type Relation = {
  name: string;
  view: boolean;
  columns: { name: string; type: string }[];
};

export type Grid = {
  columns: string[];
  rows: (string | null)[][];
  total: number;
};

export type QueryResult = {
  grids: Grid[];
  message: string;
  error?: boolean;
};

export type Reply = {
  schema?: Relation[];
  result: QueryResult;
};
