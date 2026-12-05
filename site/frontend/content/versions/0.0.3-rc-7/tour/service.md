# A small web service with a database

You will learn how to:

- read a JSON request into a value you can trust, and test that on its own;
- answer requests with a status and a body;
- save an order in SQLite with the value passed as a parameter;
- give the setup and the running service different grants, and read both before anything runs.

The service takes orders for a café, where an order is a number of cups from 1 to 10, and for each request it reads the order, checks it, saves it and says what happened.

## Reading an order

An order arrives as a JSON document, and `quantity` reads the number of cups out of it and does nothing else, so the tests below it can try every kind of order without a server.

```program
in: tour-11
show: order.rava
run: rava test order.rava
answer: order.test.txt
```

## Reading it

- `type OrderIssue is either` lists every way an order can be wrong, and `quantity` gives back either the number of cups or one of those reasons.
- `call Json.json tree(from: document)` turns the JSON into a tree you can look into, and `DataNode.ObjectNode` is the case for an object such as `{"quantity": 2}`.
- `extract value for "quantity" from fields` answers `present` with the value, or `absent` when the object has no such field.
- `round to integer` rounds the number, and turning the result back into a `Number` and comparing it with the original tells you whether the order was a whole number of cups, so 1.5 is refused.
- `refused` runs `quantity` and checks that it fails for the expected reason, which keeps each test to one line.
- `json"""..."""` is a JSON literal, and Rava checks it when it checks the program.

## The service

`answer` is called once for each request, sends anything that is not a POST to `/orders` away with the right status, and lets only a request that passes `quantity` reach the database. The display opens on `answer`, with `save` above it and `main` below.

```program
in: tour-11
show: cafe.rava lines 64-93
run: rava inspect --permissions cafe.rava
answer: cafe.permissions.txt
```

`rava inspect --permissions` reads the program without running it and lists the two grants `main` asks for, a listener for requests and a database, with every action a grant of that kind can carry. The policy you start it with decides which of those actions it actually gets.

## Reading it

- `answer(request request of Server.Request, with store of Database.DatabaseGrant)` receives the request and the database grant that `main` gave to the server.
- `when request.path is "/orders"` answers 404 for every other address, and `return` ends the function there.
- `when request.method` has a case for `Client.Method.Post` and `is anything` for every other method, which gets 405.
- `Server.json body(of: request)` reads the body as JSON, and a body that is not JSON gets 400.
- An order that `quantity` refuses gets 422, and a saved order gets 201.
- In `save`, the SQL text has `?1` where the quantity goes, and `Database.Parameter.Integer with quantity` passes the value separately, so nothing a customer sends can become part of the SQL.
- `save` takes a lease on the database, runs the statement and releases the lease, and each step can fail, so each one ends with `?`.
- `requires [FileRead, FileWrite, Network, State]` says what the database work does, and every function that calls `save` says the same.
- `main` selects the database `cafe.db` without creating it, and `Server.serve` calls `answer` for each request until the service stops.

## Two programs, two policies

A separate program creates the table once, and it may create the database and change its tables, while the service may only read and write rows.

```program
in: tour-11
show: setup.rava
show: setup.toml
run: rava plan setup.rava --grants setup.toml
answer: setup.plan.txt
```

The service's policy grants one port on this computer, answers only requests that come from this computer, and sets limits on connections, sizes and time.

```program
in: tour-11
show: service.toml
run: rava plan cafe.rava --grants service.toml
answer: cafe.plan.txt
```

`rava plan` shows each grant with the policy line it comes from, the actions it allows and every limit, whether the policy set it or the profile supplies it, and nothing has run yet.

## A recorded run

A service keeps running until you stop it, so the run below was recorded on rc-7 instead of being run again for this page. With an empty `data` folder next to the files, prepare the database and then start the service:

```bash
rava run setup.rava --grants setup.toml
rava run cafe.rava --grants service.toml
```

From a second terminal, send it a good order, an order that is too large, a body that is not JSON, and a GET:

```bash
curl -s -w ' %{http_code}\n' -H 'Content-Type: application/json' --data '{"quantity": 2}' http://127.0.0.1:31834/orders
curl -s -w ' %{http_code}\n' -H 'Content-Type: application/json' --data '{"quantity": 11}' http://127.0.0.1:31834/orders
curl -s -w ' %{http_code}\n' -H 'Content-Type: application/json' --data 'two cups' http://127.0.0.1:31834/orders
curl -s -w ' %{http_code}\n' http://127.0.0.1:31834/orders
```

Each line shows the body and then the status:

```output
Order saved 201
Order from 1 to 10 cups 422
Send the order as JSON 400
Send orders with POST 405
```

Pressing Ctrl-C stops the service, and `main` returns a report of what it served:

```output
perfect(Rava.HttpServer.ServeReport { accepted: 4, served: 4, successful: 1, redirections: 0, client_errors: 3, server_errors: 0, handler_faults: 0, cancellations: 0, refused: 0, longest_nanoseconds: 32648625, reason: Rava.HttpServer.StopReason.Signal })
```

Only the first order reached the database, which then held one row with a quantity of 2.

## When a method is left out

Without the `is anything` case, Rava refuses `answer` and names every method that has no answer:

```program
in: tour-11
show: post-only.rava lines 75-91
run: rava check post-only.rava
answer: post-only.check.txt
```

````aside
Coming from another language
In many web frameworks a handler can read any file, open any connection and reach any database the process can, and the port and limits live in settings far from the code. A query built by joining strings with the request's values is a common way for a request to rewrite the SQL.
````

````aside
Why Rava does it this way
A service runs for a long time and answers people you do not know, so the person who starts it should be able to see, before it starts, which port it opens, who may reach it and which database it may change. Keeping the setup's power to create tables out of the running service means that no request, and no bug in `answer`, can change the shape of the database.
````

## Try it

1. Add a test that an order of zero cups is refused because it is out of range.

````aside
Answer
`refused` already does the work, so the test is one line, and it passes because 0 is below the lowest order.

```program
in: tour-11/answer-1
show: order.rava lines 75-79
run: rava test order.rava
answer: test.txt
```
````

2. Why does the service's policy leave out `create` and `migrate`, when the setup has both?

````aside
Answer
The service only ever adds rows to a table that already exists, so it needs `read` and `write` and nothing more. If it had `create` and `migrate`, a mistake in its code could create a new database or change a table while customers are using it.
````

## Recap

- Read the request into a checked value first, and test that reading without a server.
- `answer` gives every request a status, and Rava makes sure every method has one.
- SQL takes values as parameters, never as part of its text.
- The setup and the service run with different policies, and `rava plan` shows each one before it runs.

The exact rules are in the specification, under [effects and capability security](/docs/reference/specification#19-effects-and-capability-security) and [native structured media](/docs/reference/specification#21-native-structured-media). The last page of the tour works with answers from a model, and keeps your own rules in charge of what happens next.
