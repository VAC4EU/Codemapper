import { Component, Inject } from '@angular/core';
import { MAT_DIALOG_DATA } from '@angular/material/dialog';

@Component({
  selector: 'app-import-warnings-dialog',
  templateUrl: './import-warnings-dialog.component.html',
  styleUrl: './import-warnings-dialog.component.scss',
  standalone: false,
})
export class ImportWarningsDialogComponent {
  constructor(@Inject(MAT_DIALOG_DATA) public data: { warnings: string[] }) {}
}
