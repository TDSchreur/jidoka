## Fixed

- A run shared by several coordinator sessions is now blocked with "Usage limit reached" when one of them hits a limit after another finished its response, instead of showing "Agent stopped; it may need you" (#835).
