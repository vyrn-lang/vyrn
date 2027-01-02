# std/web/forms

The form a request sends: its text fields and its uploaded files.

```vyrn
import { formOf } from "std/web/forms"
import { Request, Response } from "std/http"

fn handle(req: Request) -> Response {
    match formOf(req) {
        Ok(form) => {
            if let Some(photo) = form.file("photo") {
                return Response.text(200, "text/plain", "\{photo.fileName}: \{photo.content.length} bytes")
            }
            return Response.text(400, "text/plain", "choose a photo")
        },
        Err(e) => {
            return Response.text(e.status, "text/plain", e.why)
        },
    }
}
```

It reads both encodings a browser sends: `application/x-www-form-urlencoded`
and `multipart/form-data`, which carries files (RFC 7578). The whole body is
in memory, and `std/web/server`'s `Limits` say how large it may be.

## FormText

```vyrn
type FormText = { name: String, value: String }
```

A field a user typed or chose.

## FormFile

```vyrn
type FormFile = { name: String, fileName: String, contentType: String, content: Array<UInt8> }
```

A file a user chose. `fileName` and `contentType` are what the client says: a name
may hold `../`, so do not use it as a path, and a line end, which is no `HeaderValue`.

## Form

```vyrn
type Form = { texts: Array<FormText>, files: Array<FormFile> }
```

The fields of a form, in the order the client sent them. A name may repeat.

## NotForm

```vyrn
type NotForm = { status: Int64, why: String }
```

Why a request holds no form: the status to answer it with, 415 for another
content type, 400 for a broken body and 413 for too many fields, and a text that says why.

## Form.field

```vyrn
fn Form.field(self: Form, name: String) -> Option<String>
```

The first text field `name`.

## Form.file

```vyrn
fn Form.file(self: Form, name: String) -> Option<FormFile>
```

The first file `name`. A file input the user left empty sends a file with
no name and no bytes, which is `None` here.

## formOf

```vyrn
fn formOf(req: Request) -> Result<Form, NotForm>
```

The form in the body of `req`, of at most 1,000 fields and files.

## formWithin

```vyrn
fn formWithin(req: Request, most: Int64) -> Result<Form, NotForm>
```

`formOf` for a form of at most `most` fields and files. A short body can
spell many, and each takes far more memory than its bytes, so more are
refused with 413.
