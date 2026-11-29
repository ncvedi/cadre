# Production AWS Reference Module: S3 Object Lock (SEC Rule 204-2 Compliance Mode)
# + KMS CMEK + VPC-isolated Cadre Audit Archive (Track X4).

terraform {
  required_version = ">= 1.6.0"
  required_providers {
    aws = {
      source  = "hashicorp/aws"
      version = ">= 5.0"
    }
  }
}

variable "firm_prefix" {
  type        = string
  description = "Short unique prefix for firm resources"
}

variable "worm_retention_days" {
  type        = number
  default     = 2555 # 7 years
  description = "S3 Object Lock Compliance Mode retention window"
}

resource "aws_kms_key" "cadre_cmek" {
  description             = "Cadre CMEK for Postgres backups and WORM audit archives"
  deletion_window_in_days = 30
  enable_key_rotation     = true
}

resource "aws_s3_bucket" "cadre_worm" {
  bucket              = "${var.firm_prefix}-cadre-worm-audit"
  object_lock_enabled = true
}

resource "aws_s3_bucket_versioning" "cadre_worm" {
  bucket = aws_s3_bucket.cadre_worm.id
  versioning_configuration {
    status = "Enabled"
  }
}

resource "aws_s3_bucket_server_side_encryption_configuration" "cadre_worm" {
  bucket = aws_s3_bucket.cadre_worm.id
  rule {
    apply_server_side_encryption_by_default {
      kms_master_key_id = aws_kms_key.cadre_cmek.arn
      sse_algorithm     = "aws:kms"
    }
  }
}

resource "aws_s3_bucket_object_lock_configuration" "cadre_worm" {
  bucket = aws_s3_bucket.cadre_worm.id
  rule {
    default_retention {
      mode = "COMPLIANCE"
      days = var.worm_retention_days
    }
  }
}

output "worm_bucket_name" {
  value = aws_s3_bucket.cadre_worm.bucket
}

output "cmek_key_arn" {
  value = aws_kms_key.cadre_cmek.arn
}
