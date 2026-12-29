export type Account = {
  id: string;
  name: string;
  provider: string;
};

export type Instrument = {
  ticker: string;
  name: string;
  currency: string;
  class: string;
  method: "face_value" | "quote";
};

type Portfolio = {
  accounts: Account[];
  instruments: Instrument[];
};

type Holding = {
  account_id: string;
  ticker: string;
  quantity: string;
};

type PriceObservation = {
  price: string;
  source: string;
  observed_on: string;
};

type FxObservation = {
  rate: string;
  source: string;
  observed_on: string;
};

export type Position = {
  position: Holding;
  account: Account;
  instrument: Instrument;
  price: PriceObservation | null;
  fx: FxObservation | null;
  value: string | null;
  warning: string | null;
};

export type Inventory = {
  index: number;
  revision: number;
  dates: string[];
  portfolio: Portfolio;
  positions: Position[];
};

export type Action =
  | { action: "copy"; date: string }
  | { action: "add_account"; name: string; provider: string }
  | ({ action: "set" } & Holding)
  | { action: "remove"; account_id: string; ticker: string };
