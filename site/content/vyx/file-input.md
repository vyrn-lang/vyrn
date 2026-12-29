---
title: "File input"
description: "A field for one or several files, with a label and a hint."
group: "Forms"
order: 16
---

## Example {#example}

[PhotoUpload](../../demos/PhotoUpload.vyx)

The field opens the file dialog of the browser. Files can also be dropped on it. [Forms and uploads](/web/server.html#forms) shows how a server reads them.

## Props {#props}

`accept` filters the files in the dialog. The reader can turn the filter off, and the server has to check the type of a file.

[FileInput](../../../std/uikit/FileInput.vyx)
