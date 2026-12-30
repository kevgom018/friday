import { QueryClient } from "@tanstack/react-query";

/** Friday says when something changes, so nothing is loaded again on a timer or by focus.
 * `networkMode`: fridayd is on this computer, so being offline doesn't matter. */
export function createQueries(): QueryClient {
  return new QueryClient({
    defaultOptions: {
      queries: {
        retry: false,
        staleTime: Number.POSITIVE_INFINITY,
        refetchOnWindowFocus: false,
        refetchOnReconnect: false,
        networkMode: "always",
      },
    },
  });
}
