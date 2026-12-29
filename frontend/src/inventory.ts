export type Account = { id: string; name: string; provider: string };
export type Instrument = {
  ticker: string;
  name: string;
  currency: string;
  class: string;
  method: "face_value" | "quote";
};
export type Inventory = {
  index: number;
  revision: number;
  dates: string[];
  portfolio: { accounts: Account[]; instruments: Instrument[] };
  positions: Position[];
};
export type Action =
  | { action: "copy"; date: string }
  | { action: "add_account"; name: string; provider: string }
  | { action: "set"; account_id: string; ticker: string; quantity: string }
  | { action: "remove"; account_id: string; ticker: string };
export type Position = {
  position: { account_id: string; ticker: string; quantity: string };
  account: Account;
  instrument: Instrument;
  price: { price: string; source: string; observed_on: string } | null;
  fx: { rate: string; source: string; observed_on: string } | null;
  value: string | null;
  warning: string | null;
};
